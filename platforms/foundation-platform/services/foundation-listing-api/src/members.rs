//! The member service the listing service asks: who a member is, which offices and businesses they hold, and a
//! business's standing with the tax office.

use anyhow::Context;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::Value;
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
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct OwnershipPapers {
    /// They opened its title deed.
    pub title_deed: bool,
    /// One of its papers is not painted yet.
    pub unpainted: bool,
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

    /// The member the sign-in token `bearer` names (`GET /v1/members/me/id`); `None` when its person is no member.
    ///
    /// # Errors
    /// The member service refused the token, or did not answer.
    pub async fn member_id(&self, bearer: &str) -> Result<Option<Uuid>, MemberError> {
        #[derive(Deserialize)]
        struct MemberRef {
            member_id: Uuid,
        }
        let response = self.get("/v1/members/me/id", bearer).await?;
        match response.status() {
            reqwest::StatusCode::OK => response
                .json::<MemberRef>()
                .await
                .map(|member| Some(member.member_id))
                .map_err(|_| MemberError::Unavailable),
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            reqwest::StatusCode::UNAUTHORIZED => Err(MemberError::Unauthorized),
            status => {
                tracing::error!(%status, "the member service refused the member id");
                Err(MemberError::Unavailable)
            }
        }
    }

    /// The offices the sign-in token `bearer`'s member holds a place in now (`GET /v1/members/me/brokerages`); none when
    /// its person is no member.
    ///
    /// # Errors
    /// The member service refused the token, or did not answer.
    pub async fn offices(&self, bearer: &str) -> Result<Vec<Uuid>, MemberError> {
        self.mine(bearer, "/v1/members/me/brokerages", "brokerage_id")
            .await
    }

    /// The businesses the sign-in token `bearer`'s member represents now (`GET /v1/members/me/businesses`); none when
    /// its person is no member.
    ///
    /// # Errors
    /// The member service refused the token, or did not answer.
    pub async fn businesses(&self, bearer: &str) -> Result<Vec<Uuid>, MemberError> {
        self.mine(bearer, "/v1/members/me/businesses", "business_id")
            .await
    }

    /// The `id` of each membership `path` answers for `bearer`'s member.
    async fn mine(&self, bearer: &str, path: &str, id: &str) -> Result<Vec<Uuid>, MemberError> {
        let response = self.get(path, bearer).await?;
        match response.status() {
            reqwest::StatusCode::OK => response
                .json::<Vec<serde_json::Map<String, Value>>>()
                .await
                .map_err(|_| MemberError::Unavailable)?
                .iter()
                .map(|held| {
                    held.get(id)
                        .and_then(Value::as_str)
                        .and_then(|held| Uuid::parse_str(held).ok())
                        .ok_or(MemberError::Unavailable)
                })
                .collect(),
            reqwest::StatusCode::NOT_FOUND => Ok(Vec::new()),
            reqwest::StatusCode::UNAUTHORIZED => Err(MemberError::Unauthorized),
            status => {
                tracing::error!(%status, path, "the member service refused the member's memberships");
                Err(MemberError::Unavailable)
            }
        }
    }

    /// Whether `member` holds a place in the office `brokerage` now (`GET /v1/brokerages/{b}/members/{m}`): `Some`
    /// whether the office is suspended (휴업, 업무정지), or `None`.
    ///
    /// # Errors
    /// The member service did not answer.
    pub async fn holds(&self, brokerage: Uuid, member: Uuid) -> Result<Option<bool>, MemberError> {
        self.is_member(&format!("/v1/brokerages/{brokerage}/members/{member}"))
            .await
    }

    /// Whether `member` represents the business `business` now (`GET /v1/businesses/{b}/members/{m}`): `Some`
    /// whether the business is suspended (휴업), or `None`.
    ///
    /// # Errors
    /// The member service did not answer.
    pub async fn represents(
        &self,
        business: Uuid,
        member: Uuid,
    ) -> Result<Option<bool>, MemberError> {
        self.is_member(&format!("/v1/businesses/{business}/members/{member}"))
            .await
    }

    /// What the tax office says of the business `business` now (`GET /v1/businesses/{b}/standing`, which asks it and
    /// answers the standing last kept when it says nothing of the number): `open`, `suspended`, `closed` or `unknown`; `None` when the member service gave no such answer, and the listing goes on the membership's own
    /// word, as before this ask.
    pub async fn standing(&self, business: Uuid) -> Option<String> {
        let response = self
            .get(&format!("/v1/businesses/{business}/standing"), &self.secret)
            .await
            .ok()?;
        if response.status() != reqwest::StatusCode::OK {
            tracing::warn!(status = %response.status(), "the member service gave no business standing");
            return None;
        }
        let answer: Value = response.json().await.ok()?;
        answer["standing"].as_str().map(str::to_owned)
    }

    /// What staff may decide `listing` on: whether they opened a title deed uploaded for it since `since`, and whether a
    /// paper of it is not painted yet (`GET /v1/listings/{l}/ownership/opened`).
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

    /// `member`'s place in the office `brokerage` now (`GET /v1/brokerages/{b}/members/{m}`), as the member service
    /// answers it (its `role`, `suspended`, `representative_member_id`), or `None`.
    ///
    /// # Errors
    /// The member service did not answer.
    pub async fn office_membership(
        &self,
        brokerage: Uuid,
        member: Uuid,
    ) -> Result<Option<Value>, MemberError> {
        self.membership(&format!("/v1/brokerages/{brokerage}/members/{member}"))
            .await
    }

    async fn is_member(&self, path: &str) -> Result<Option<bool>, MemberError> {
        Ok(self
            .membership(path)
            .await?
            .map(|membership| membership["suspended"].as_bool().unwrap_or(false)))
    }

    async fn membership(&self, path: &str) -> Result<Option<Value>, MemberError> {
        let response = self.get(path, &self.secret).await?;
        match response.status() {
            reqwest::StatusCode::OK => Ok(Some(
                response
                    .json()
                    .await
                    .map_err(|_| MemberError::Unavailable)?,
            )),
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            status => {
                tracing::error!(%status, "the member service refused a membership");
                Err(MemberError::Unavailable)
            }
        }
    }
}
