//! The platform member API: gongzzang keeps no member of its own. A member's routes are called with
//! the member's own sign-in token, passed through; a notification to another member with gongzzang's workload token.

use circuit_breaker::{execute, Breaker, BreakerError, Policy};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{parse_foundation_endpoint_url, FoundationEndpointUrlError};

mod consent;
mod sign_in;
pub use consent::{Consent, ConsentAction, ConsentTerms, Consented};
pub use sign_in::SignInAnswer;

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
    /// One of the member contract's `Notification.kind`s.
    pub kind: String,
    /// The kind of what it is about.
    pub target_kind: String,
    /// The id of what it is about.
    pub target_id: String,
    /// What was decided (`Notification.detail`), or none.
    pub detail: Option<serde_json::Value>,
    /// When it was read (RFC 3339), or none.
    pub read_at: Option<String>,
    /// When it came (RFC 3339).
    pub created_at: String,
}

/// Why a sign-in is of no member who may act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoMember {
    /// They have not signed up (404).
    NotJoined,
    /// They are suspended (403 `suspended`).
    Suspended,
    /// They left (403 `left`).
    Left,
}

/// What a sign-in is (`SignInState` of the member contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInState {
    /// Not signed up.
    None,
    /// A member who may act.
    Member,
    /// A suspended member.
    Suspended,
    /// One who left.
    Left,
}

/// A member's suspension (`Suspension` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspension {
    /// When it ends by itself (RFC 3339), or no end.
    pub until: Option<String>,
    /// The rule they broke, or none was kept.
    pub rule: Option<String>,
}

/// What a sign-in is now (`MyStanding` of the member contract): no personal value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    /// What it is.
    pub state: SignInState,
    /// Whether they hold an identity verification: an old Gongzzang member imported without a CI does not, and
    /// verifies once at their next sign-in.
    pub identity_verified: bool,
    /// The suspension of a suspended member.
    pub suspension: Option<Suspension>,
    /// Until when one who left may come back (RFC 3339).
    pub may_return_until: Option<String>,
}

/// What recording a member's identity verification came to (`recordIdentityVerification`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityRecorded {
    /// The member holds the verification (204).
    Verified,
    /// Another member holds it: this sign-in's logins are theirs now and this member left; sign in again (409
    /// `linked`).
    Linked,
    /// The member who holds it left: they may come back with that sign-in, and after their erasing this one may record it
    /// (409 `other_left`).
    OtherLeft,
    /// Refused (422): `identity_refused` (the agency did not take the token) or `identity_mismatch` (the member holds
    /// another person's verification).
    Refused(String),
    /// The sign-in has no member, or they left (404).
    NotAMember,
    /// The agency, the sign-in directory or the erasure ledger could not be reached, or is not set up yet (503).
    Unavailable,
}

/// A started identity verification (`IdentityVerification` of the member contract): the agency's window and the handle
/// the result token is sent back with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentityVerification {
    /// The agency's window the browser opens.
    pub auth_url: String,
    /// Sealed to the member and the window: the result token's first part, before `.` and the window's id.
    pub handle: String,
}

/// What starting an identity verification came to (`startIdentityVerification`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityVerificationStarted {
    /// The window to open (201).
    Started(IdentityVerification),
    /// The return URL is not one of our apps' (422).
    ReturnUrlRefused,
    /// No agency configured yet, or it could not be asked (503).
    Unavailable,
}

/// What a sign-up came to (`signUp`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignedUp {
    /// A new member (201).
    Created,
    /// This sign-in already is a member (409).
    AlreadyMember,
    /// The verification's member exists: this sign-in is linked to them, and the next sign-in is that member (409
    /// `linked`).
    Linked,
    /// The member this sign-in was left: they come back with it (409 `leaving`).
    Leaving,
    /// The member who holds the verification left and is being erased; they may sign up after it (409 `erasing`).
    Erasing,
    /// The verification agency did not take the token: forged, reused or expired (422).
    IdentityRefused,
    /// The verification agency or the sign-in directory could not be reached, or is not set up yet (503).
    Unavailable,
    /// A required version of joining is not among the consents (403): the action's versions, to ask again.
    ConsentRequired(Box<ConsentAction>),
    /// A consent names a version joining does not ask now (422 `consent_not_current`).
    ConsentNotCurrent,
    /// A required kind of joining has no current version: joining is closed (503 `consent_unpublished`).
    ConsentUnpublished,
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
    /// A client of the member API at `base_url`.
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
            let request = self.client.request(method.clone(), url);
            // A public read (the terms) goes without a sign-in.
            let request = if token.is_empty() {
                request
            } else {
                request.bearer_auth(token)
            };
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

    /// The word of a refusal (`Problem.code`), whatever the status.
    async fn code(response: reqwest::Response) -> Result<String, MemberApiError> {
        Ok(Self::refusal(response).await?.0)
    }

    /// The word of a refusal and the fields it is about (`Problem.violations`).
    async fn refusal(response: reqwest::Response) -> Result<(String, Vec<String>), MemberApiError> {
        #[derive(Deserialize)]
        struct Violation {
            field: String,
        }
        #[derive(Deserialize)]
        struct Problem {
            code: String,
            #[serde(default)]
            violations: Vec<Violation>,
        }
        let Problem { code, violations } = Self::decode(response).await?;
        Ok((code, violations.into_iter().map(|one| one.field).collect()))
    }

    /// The id of the member `token` signs in as, or why there is none who may act.
    ///
    /// # Errors
    /// The call failed or the token was refused.
    pub async fn member_id(&self, token: &str) -> Result<Result<String, NoMember>, MemberApiError> {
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
        match response.status() {
            StatusCode::NOT_FOUND => Ok(Err(NoMember::NotJoined)),
            StatusCode::FORBIDDEN => match Self::code(response).await?.as_str() {
                "suspended" => Ok(Err(NoMember::Suspended)),
                "left" => Ok(Err(NoMember::Left)),
                _ => Err(MemberApiError::Status(StatusCode::FORBIDDEN)),
            },
            _ => Ok(Ok(Self::json::<MemberRef>(response).await?.member_id)),
        }
    }

    /// What the sign-in `token` is now: a member, a suspended one, one who left, or not signed up.
    ///
    /// # Errors
    /// The call failed or the token was refused.
    pub async fn standing(&self, token: &str) -> Result<Standing, MemberApiError> {
        let response = self
            .send(Call {
                operation: "standing",
                method: Method::GET,
                path: "v1/me/standing",
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        Self::json(response).await
    }

    /// Records the identity verification `identity_token` names for the member `token` signs in as, who has none (an
    /// old Gongzzang member imported without a CI). Sent once: the token may be good for one redemption.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn record_identity(
        &self,
        token: &str,
        identity_token: &str,
    ) -> Result<IdentityRecorded, MemberApiError> {
        let body = serde_json::json!({ "identity_token": identity_token });
        let response = self
            .send(Call {
                operation: "record_identity",
                method: Method::POST,
                path: "v1/members/me/identity",
                query: &[],
                token,
                body: Some(&body),
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(IdentityRecorded::Verified),
            StatusCode::NOT_FOUND => Ok(IdentityRecorded::NotAMember),
            StatusCode::SERVICE_UNAVAILABLE => Ok(IdentityRecorded::Unavailable),
            StatusCode::CONFLICT => Ok(match Self::code(response).await?.as_str() {
                "linked" => IdentityRecorded::Linked,
                _ => IdentityRecorded::OtherLeft,
            }),
            StatusCode::UNPROCESSABLE_ENTITY => {
                Ok(IdentityRecorded::Refused(Self::code(response).await?))
            }
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// Starts an identity verification for the member `token` signs in as, its window sending the person back to
    /// `return_url`.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn start_identity_verification(
        &self,
        token: &str,
        return_url: &str,
    ) -> Result<IdentityVerificationStarted, MemberApiError> {
        let body = serde_json::json!({ "return_url": return_url });
        let response = self
            .send(Call {
                operation: "start_identity_verification",
                method: Method::POST,
                path: "v1/members/me/identity-verifications",
                query: &[],
                token,
                body: Some(&body),
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::CREATED => Ok(IdentityVerificationStarted::Started(
                Self::decode(response).await?,
            )),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(IdentityVerificationStarted::ReturnUrlRefused),
            StatusCode::SERVICE_UNAVAILABLE => Ok(IdentityVerificationStarted::Unavailable),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// Signs the person `token` signs in as up, a person with their own contact, by the identity verification
    /// `identity_token` names when there is one: one person is one member, so a verification whose member exists
    /// links this sign-in to them. Sent once with a verification, whose token may be good for one redemption. The
    /// member API keeps `consents` with the new member, and refuses before the verification when a required version of
    /// joining is missing (`ConsentRequired`).
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn sign_up(
        &self,
        token: &str,
        (name, email): (Option<&str>, Option<&str>),
        identity_token: &str,
        consents: &[String],
    ) -> Result<SignedUp, MemberApiError> {
        let body = serde_json::json!({
            "kind": "person",
            "contact": { "name": name, "email": email },
            "identity_token": identity_token,
            "consents": consents,
        });
        let response = self
            .send(Call {
                operation: "sign_up",
                method: Method::POST,
                path: "v1/members/me",
                query: &[],
                token,
                body: Some(&body),
                retry: false,
            })
            .await?;
        let status = response.status();
        if status == StatusCode::CREATED {
            return Ok(SignedUp::Created);
        }
        // A proxy's refusal has no word.
        let code = Self::code(response).await.unwrap_or_default();
        if code == "consent_required" {
            let action = self.action_terms("membership").await?;
            return Ok(SignedUp::ConsentRequired(Box::new(action)));
        }
        not_signed_up(status, &code)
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

/// What the member service's refusal of a sign-up means, by its word.
fn not_signed_up(status: StatusCode, code: &str) -> Result<SignedUp, MemberApiError> {
    match code {
        "already_member" => Ok(SignedUp::AlreadyMember),
        "linked" => Ok(SignedUp::Linked),
        "leaving" => Ok(SignedUp::Leaving),
        "erasing" => Ok(SignedUp::Erasing),
        "identity_refused" => Ok(SignedUp::IdentityRefused),
        "consent_not_current" => Ok(SignedUp::ConsentNotCurrent),
        "consent_unpublished" => Ok(SignedUp::ConsentUnpublished),
        _ if status == StatusCode::SERVICE_UNAVAILABLE => Ok(SignedUp::Unavailable),
        _ => Err(MemberApiError::Status(status)),
    }
}

#[cfg(test)]
mod tests {
    use reqwest::StatusCode;

    use super::{not_signed_up, uuid_segment, MemberApiClient, SignedUp};

    #[test]
    fn a_target_is_one_path_segment_each() {
        assert_eq!(
            MemberApiClient::interest_path("listing", "a/b?c")
                .ok()
                .as_deref(),
            Some("v1/members/me/interests/listing/a%2Fb%3Fc")
        );
        assert!(uuid_segment("0193b8e0-0000-7000-8000-000000000001").is_ok());
        assert!(uuid_segment("../me").is_err());
    }

    #[test]
    fn a_refused_sign_up_is_read_by_its_word_and_a_503_without_one_as_no_agency() {
        let read = |status, code| not_signed_up(status, code).ok();
        for (status, code, means) in [
            (
                StatusCode::CONFLICT,
                "already_member",
                SignedUp::AlreadyMember,
            ),
            (StatusCode::CONFLICT, "linked", SignedUp::Linked),
            (StatusCode::CONFLICT, "leaving", SignedUp::Leaving),
            (StatusCode::CONFLICT, "erasing", SignedUp::Erasing),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "identity_refused",
                SignedUp::IdentityRefused,
            ),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "consent_not_current",
                SignedUp::ConsentNotCurrent,
            ),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "consent_unpublished",
                SignedUp::ConsentUnpublished,
            ),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "unavailable",
                SignedUp::Unavailable,
            ),
            (StatusCode::SERVICE_UNAVAILABLE, "", SignedUp::Unavailable),
        ] {
            assert_eq!(read(status, code), Some(means), "{status} {code}");
        }
        assert_eq!(read(StatusCode::BAD_REQUEST, "bad_body"), None);
        assert_eq!(read(StatusCode::CONFLICT, ""), None);
    }
}
