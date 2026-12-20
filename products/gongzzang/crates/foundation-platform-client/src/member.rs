//! The platform member API: gongzzang keeps no member of its own. A member's routes are called with
//! the member's own sign-in token, passed through; a notification to another member with gongzzang's workload token.

use circuit_breaker::{execute, Breaker, BreakerError, Policy};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{parse_foundation_endpoint_url, FoundationEndpointUrlError};

/// What a member keeps an eye on (`Interest` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberInterest {
    /// `listing`, `parcel`, `court_auction`, `manufacturer` or `industrial_complex`.
    pub target_kind: String,
    /// The target's id in its own domain.
    pub target_id: String,
    /// When the interest was taken (RFC 3339).
    pub since: String,
}

/// What a member was told (`Notification` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberNotification {
    /// The notification's id.
    pub notification_id: String,
    /// `listing_approved`, `listing_rejected` or `listing_bookmarked`.
    pub kind: String,
    /// The kind of what it is about.
    pub target_kind: String,
    /// The id of what it is about.
    pub target_id: String,
    /// The member who caused it, or none.
    pub actor_member_id: Option<String>,
    /// When it was read (RFC 3339), or none.
    pub read_at: Option<String>,
    /// When it came (RFC 3339).
    pub created_at: String,
}

/// A member's place in a brokerage (`BrokerageMembership` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokerageMembership {
    /// The brokerage's id.
    pub brokerage_id: String,
    /// `representative`, `broker` or `assistant`.
    pub role: String,
    /// When the place came to stand as it does (RFC 3339).
    pub since: String,
}

/// A request to join a brokerage, waiting for its representative (`BrokerageRequest` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokerageRequest {
    /// The brokerage's id.
    pub brokerage_id: String,
    /// The member who asks.
    pub member_id: String,
    /// `broker` or `assistant`, as the roster lists them.
    pub role: String,
    /// When they asked (RFC 3339).
    pub requested_at: String,
    /// Their masked email (`h***@g***.com`), so the representative knows whom they let in; only in the list.
    #[serde(default)]
    pub contact_hint: Option<String>,
}

/// What a brokerage claim came to (`claimBrokerage`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerageClaimed {
    /// The office's representative holds the place now (200).
    Joined(BrokerageMembership),
    /// Another member of the office waits for the representative (202).
    Requested(BrokerageRequest),
    /// The sign-in has no member, or they left (404).
    NotAMember,
    /// The member has no identity verification on record (403).
    NotVerified,
    /// Refused, and counted against the member's day (422): `invalid`, `identity_refused`,
    /// `identity_mismatch` or `no_match`.
    Refused(String),
    /// Refused too often in the last day (429).
    TooManyFailures,
    /// Found only in the live register; the roster takes the office in a day or two (409).
    OfficeNotInRoster,
    /// The verification agency or the roster could not answer (503).
    Unavailable,
}

/// What a representative's decision came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerageDecided {
    /// Approved: the member's place now (200).
    Approved(BrokerageMembership),
    /// Refused (204).
    Refused,
    /// The caller does not represent the office (403).
    NotRepresentative,
    /// No request of that member waits there (404).
    NoRequest,
}

/// Why a member API call gave no answer.
#[derive(Debug, Error)]
pub enum MemberApiError {
    /// The token was refused (401).
    #[error("the member API refused the token")]
    Unauthorized,
    /// The request was refused with this status.
    #[error("the member API answered {0}")]
    Status(StatusCode),
    /// The answer is not the contract's.
    #[error("the member API's answer does not parse: {0}")]
    Decode(String),
    /// The call failed, or the circuit is open.
    #[error("the member API could not be reached: {0}")]
    Circuit(#[from] BreakerError<MemberApiHttpError>),
}

/// One attempt's failure, which the breaker may retry.
#[derive(Debug, Error)]
pub enum MemberApiHttpError {
    /// The URL could not be built.
    #[error("the member API URL could not be built: {0}")]
    BuildUrl(String),
    /// The transport failed.
    #[error("the member API request failed: {0}")]
    Request(#[from] reqwest::Error),
    /// A status worth retrying.
    #[error("the member API answered {0}, worth retrying")]
    RetriableStatus(StatusCode),
}

/// One call: its name for the breaker's log, its route, the member's sign-in token it carries and its body.
struct Call<'a> {
    operation: &'static str,
    method: Method,
    path: &'a str,
    query: &'a [(&'a str, String)],
    token: &'a str,
    body: Option<&'a serde_json::Value>,
    /// Whether a failed attempt is tried again: not for a call whose body may be good once (a verification's token).
    retry: bool,
}

/// The member API's client.
pub struct MemberApiClient {
    base_url: reqwest::Url,
    /// Every send using this client is owned by `send` below.
    #[allow(clippy::disallowed_types)]
    client: reqwest::Client,
    breaker: Breaker,
    policy: Policy,
}

impl MemberApiClient {
    /// A client of the member API at `base_url` (the API edge).
    ///
    /// # Errors
    /// The URL is not a Foundation endpoint, or the HTTP client cannot be built.
    pub fn new(base_url: &str) -> Result<Self, MemberApiConfigError> {
        let base_url = parse_foundation_endpoint_url(base_url)?;
        #[allow(clippy::disallowed_types)]
        let client = reqwest::Client::builder().build()?;
        Ok(Self {
            base_url,
            client,
            breaker: Breaker::new(),
            policy: Policy::foundation_platform_default(),
        })
    }

    async fn send(&self, call: Call<'_>) -> Result<reqwest::Response, MemberApiError> {
        let Call {
            operation,
            method,
            path,
            query,
            token,
            body,
            retry,
        } = call;
        let policy = if retry {
            self.policy
        } else {
            Policy {
                max_retries: 0,
                ..self.policy
            }
        };
        let response = execute(&self.breaker, &policy, operation, || async {
            let mut url = self
                .base_url
                .join(path)
                .map_err(|error| MemberApiHttpError::BuildUrl(error.to_string()))?;
            if !query.is_empty() {
                url.query_pairs_mut().extend_pairs(query);
            }
            let request = self.client.request(method.clone(), url).bearer_auth(token);
            let request = match body {
                Some(body) => request.json(body),
                None => request,
            };
            let response = request.send().await?;
            let status = response.status();
            if retry && (status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS) {
                return Err(MemberApiHttpError::RetriableStatus(status));
            }
            Ok(response)
        })
        .await?;
        match response.status() {
            StatusCode::UNAUTHORIZED => Err(MemberApiError::Unauthorized),
            _ => Ok(response),
        }
    }

    async fn json<T: serde::de::DeserializeOwned>(
        response: reqwest::Response,
    ) -> Result<T, MemberApiError> {
        if !response.status().is_success() {
            return Err(MemberApiError::Status(response.status()));
        }
        Self::decode(response).await
    }

    /// The body, whatever the status.
    async fn decode<T: serde::de::DeserializeOwned>(
        response: reqwest::Response,
    ) -> Result<T, MemberApiError> {
        response
            .json()
            .await
            .map_err(|error| MemberApiError::Decode(error.to_string()))
    }

    /// The id of the member `token` signs in as, or `None` when they have not signed up (or left).
    ///
    /// # Errors
    /// The call failed or the token was refused.
    pub async fn member_id(&self, token: &str) -> Result<Option<String>, MemberApiError> {
        #[derive(Deserialize)]
        struct MemberRef {
            member_id: String,
        }
        let response = self
            .send(Call {
                operation: "member_id",
                method: Method::GET,
                path: "v1/members/me/id",
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(Self::json::<MemberRef>(response).await?.member_id))
    }

    /// The brokerages the member `token` signs in as belongs to; none when they have not signed up.
    /// A broker is a member who holds an office here, not a role in the token.
    ///
    /// # Errors
    /// The call failed or the token was refused.
    pub async fn brokerages(
        &self,
        token: &str,
    ) -> Result<Vec<BrokerageMembership>, MemberApiError> {
        #[derive(Deserialize)]
        struct Member {
            brokerages: Vec<BrokerageMembership>,
        }
        let response = self
            .send(Call {
                operation: "brokerages",
                method: Method::GET,
                path: "v1/members/me",
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        Ok(Self::json::<Member>(response).await?.brokerages)
    }

    /// Claims the brokerage `registration_no` names for the member `token` signs in as, by the identity verification
    /// `identity_token` names: its name is compared with the broker roster and never kept. Sent once: the token may be
    /// good for one redemption.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn claim_brokerage(
        &self,
        token: &str,
        registration_no: &str,
        identity_token: &str,
    ) -> Result<BrokerageClaimed, MemberApiError> {
        #[derive(Deserialize)]
        struct Refusal {
            result: String,
        }
        let body = serde_json::json!({
            "registration_no": registration_no,
            "identity_token": identity_token,
        });
        let response = self
            .send(Call {
                operation: "claim_brokerage",
                method: Method::POST,
                path: "v1/members/me/brokerages",
                query: &[],
                token,
                body: Some(&body),
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::OK => Ok(BrokerageClaimed::Joined(Self::decode(response).await?)),
            StatusCode::ACCEPTED => Ok(BrokerageClaimed::Requested(Self::decode(response).await?)),
            StatusCode::NOT_FOUND => Ok(BrokerageClaimed::NotAMember),
            StatusCode::FORBIDDEN => Ok(BrokerageClaimed::NotVerified),
            StatusCode::CONFLICT => Ok(BrokerageClaimed::OfficeNotInRoster),
            StatusCode::TOO_MANY_REQUESTS => Ok(BrokerageClaimed::TooManyFailures),
            StatusCode::SERVICE_UNAVAILABLE => Ok(BrokerageClaimed::Unavailable),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(BrokerageClaimed::Refused(
                Self::decode::<Refusal>(response).await?.result,
            )),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// The requests waiting in `brokerage_id`, oldest first, when the member `token` signs in as represents it;
    /// `None` when they do not.
    ///
    /// # Errors
    /// The call failed, was refused or its answer does not parse.
    pub async fn brokerage_requests(
        &self,
        token: &str,
        brokerage_id: &str,
    ) -> Result<Option<Vec<BrokerageRequest>>, MemberApiError> {
        let path = format!(
            "v1/members/me/brokerages/{}/requests",
            uuid_segment(brokerage_id)?
        );
        let response = self
            .send(Call {
                operation: "brokerage_requests",
                method: Method::GET,
                path: &path,
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        if response.status() == StatusCode::FORBIDDEN {
            return Ok(None);
        }
        Ok(Some(Self::json(response).await?))
    }

    /// The representative `token` signs in as approves or refuses `member_id`'s request to join `brokerage_id`.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn decide_brokerage_request(
        &self,
        token: &str,
        brokerage_id: &str,
        member_id: &str,
        approve: bool,
    ) -> Result<BrokerageDecided, MemberApiError> {
        let path = format!(
            "v1/members/me/brokerages/{}/requests/{}",
            uuid_segment(brokerage_id)?,
            uuid_segment(member_id)?
        );
        let body = serde_json::json!({ "approve": approve });
        let response = self
            .send(Call {
                operation: "decide_brokerage_request",
                method: Method::POST,
                path: &path,
                query: &[],
                token,
                body: Some(&body),
                retry: true,
            })
            .await?;
        match response.status() {
            StatusCode::OK => Ok(BrokerageDecided::Approved(Self::decode(response).await?)),
            StatusCode::NO_CONTENT => Ok(BrokerageDecided::Refused),
            StatusCode::FORBIDDEN => Ok(BrokerageDecided::NotRepresentative),
            StatusCode::NOT_FOUND => Ok(BrokerageDecided::NoRequest),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// Signs the person `token` signs in as up, a person with their own contact; one who already is a member
    /// is left as they are.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn sign_up(
        &self,
        token: &str,
        name: Option<&str>,
        email: Option<&str>,
    ) -> Result<(), MemberApiError> {
        let body =
            serde_json::json!({ "kind": "person", "contact": { "name": name, "email": email } });
        let response = self
            .send(Call {
                operation: "sign_up",
                method: Method::POST,
                path: "v1/members/me",
                query: &[],
                token,
                body: Some(&body),
                retry: true,
            })
            .await?;
        match response.status() {
            StatusCode::CREATED | StatusCode::CONFLICT => Ok(()),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// The member's interests that hold, newest first, of `target_kind` alone when given.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn interests(
        &self,
        token: &str,
        target_kind: Option<&str>,
    ) -> Result<Vec<MemberInterest>, MemberApiError> {
        let query: Vec<_> = target_kind
            .map(|kind| ("target_kind", kind.to_owned()))
            .into_iter()
            .collect();
        let response = self
            .send(Call {
                operation: "interests",
                method: Method::GET,
                path: "v1/members/me/interests",
                query: &query,
                token,
                body: None,
                retry: true,
            })
            .await?;
        Self::json(response).await
    }

    fn interest_path(target_kind: &str, target_id: &str) -> Result<String, MemberApiError> {
        let mut url = reqwest::Url::parse("http://member.invalid/v1/members/me/interests/")
            .map_err(|error| MemberApiError::Decode(error.to_string()))?;
        url.path_segments_mut()
            .map_err(|()| MemberApiError::Decode("no path".to_owned()))?
            .pop_if_empty()
            .push(target_kind)
            .push(target_id);
        Ok(url.path().trim_start_matches('/').to_owned())
    }

    /// Keeps the member's interest in the target: the interest, and whether it is new.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn take_interest(
        &self,
        token: &str,
        target_kind: &str,
        target_id: &str,
    ) -> Result<(bool, MemberInterest), MemberApiError> {
        let path = Self::interest_path(target_kind, target_id)?;
        let response = self
            .send(Call {
                operation: "take_interest",
                method: Method::PUT,
                path: &path,
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        let new = response.status() == StatusCode::CREATED;
        Ok((new, Self::json(response).await?))
    }

    /// Drops the member's interest in the target, held or not.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn drop_interest(
        &self,
        token: &str,
        target_kind: &str,
        target_id: &str,
    ) -> Result<(), MemberApiError> {
        let path = Self::interest_path(target_kind, target_id)?;
        let response = self
            .send(Call {
                operation: "drop_interest",
                method: Method::DELETE,
                path: &path,
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(()),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// The member's notifications of the last year, newest first.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn notifications(
        &self,
        token: &str,
        unread_only: bool,
        limit: u32,
    ) -> Result<Vec<MemberNotification>, MemberApiError> {
        let query = [
            ("unread_only", unread_only.to_string()),
            ("limit", limit.to_string()),
        ];
        let response = self
            .send(Call {
                operation: "notifications",
                method: Method::GET,
                path: "v1/members/me/notifications",
                query: &query,
                token,
                body: None,
                retry: true,
            })
            .await?;
        Self::json(response).await
    }

    /// How many of the member's notifications are unread (1000 at most).
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn unread(&self, token: &str) -> Result<i64, MemberApiError> {
        #[derive(Deserialize)]
        struct Unread {
            count: i64,
        }
        let response = self
            .send(Call {
                operation: "unread",
                method: Method::GET,
                path: "v1/members/me/notifications/unread",
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        Ok(Self::json::<Unread>(response).await?.count)
    }

    /// Marks one of the member's notifications read; `false` when it is not theirs.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn read(&self, token: &str, notification_id: &str) -> Result<bool, MemberApiError> {
        let id = uuid_segment(notification_id)?;
        let path = format!("v1/members/me/notifications/{id}/read");
        let response = self
            .send(Call {
                operation: "read",
                method: Method::POST,
                path: &path,
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(true),
            StatusCode::NOT_FOUND => Ok(false),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// Marks every unread notification of the member read, of `kind` alone when given: how many.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn read_all(&self, token: &str, kind: Option<&str>) -> Result<i64, MemberApiError> {
        #[derive(Deserialize)]
        struct Marked {
            marked: i64,
        }
        let query: Vec<_> = kind
            .map(|kind| ("kind", kind.to_owned()))
            .into_iter()
            .collect();
        let response = self
            .send(Call {
                operation: "read_all",
                method: Method::POST,
                path: "v1/members/me/notifications/read",
                query: &query,
                token,
                body: None,
                retry: true,
            })
            .await?;
        Ok(Self::json::<Marked>(response).await?.marked)
    }
}

/// `id` as a path segment: only a UUID is ever put in a path.
fn uuid_segment(id: &str) -> Result<&str, MemberApiError> {
    let valid = id.len() == 36
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-');
    if valid {
        Ok(id)
    } else {
        Err(MemberApiError::Status(StatusCode::NOT_FOUND))
    }
}

/// Invalid member API client configuration.
#[derive(Debug, Error)]
pub enum MemberApiConfigError {
    /// The URL is not a Foundation endpoint.
    #[error(transparent)]
    Endpoint(#[from] FoundationEndpointUrlError),
    /// The HTTP client could not be built.
    #[error("the HTTP client could not be built: {0}")]
    HttpClient(#[from] reqwest::Error),
}

#[cfg(test)]
mod tests {
    use super::{uuid_segment, MemberApiClient};

    #[test]
    fn a_target_is_one_path_segment_each() {
        assert_eq!(
            MemberApiClient::interest_path("listing", "lst_a/b?c")
                .ok()
                .as_deref(),
            Some("v1/members/me/interests/listing/lst_a%2Fb%3Fc")
        );
        assert!(uuid_segment("0193b8e0-0000-7000-8000-000000000001").is_ok());
        assert!(uuid_segment("../me").is_err());
    }
}
