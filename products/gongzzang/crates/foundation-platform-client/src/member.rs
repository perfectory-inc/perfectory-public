//! The platform member API: gongzzang keeps no member of its own. A member's routes are called with
//! the member's own sign-in token, passed through; a notification to another member with gongzzang's workload token.

use circuit_breaker::{execute, Breaker, BreakerError, Policy};
use reqwest::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{parse_foundation_endpoint_url, FoundationEndpointUrlError};

mod business;
mod sign_in;
pub use business::{BusinessAgent, BusinessDocumentKept, DocumentUploaded};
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

/// A member's place as the 대표 of a business the tax office confirmed (`BusinessMembership` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusinessMembership {
    /// The business's id: what a direct listing names.
    pub business_id: String,
    /// The business registration number, ten digits.
    pub business_no: String,
    /// `nts` (the tax office's record) or `staff` (documents staff checked).
    pub verified_by: String,
    /// When the place came to stand as it does (RFC 3339).
    pub since: String,
}

/// A business claim the tax office confirmed and what it came to (`BusinessClaimState` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusinessClaimState {
    /// The claim's id.
    pub claim_id: String,
    /// The business registration number, ten digits.
    pub business_no: String,
    /// The trade name the tax office confirmed.
    pub trade_name: String,
    /// `checking` (its address is being placed, minutes), `joined`, `broker_office` (refused: claim the office
    /// instead), `represented` (an old rule's: another member was its 대표), `named_in_building` (its person is the
    /// 대표 of a broker office in its building: staff decide), `address_unchecked` (its address could not be compared
    /// with the broker roster: staff decide), `delegated` (a company agent's: staff check the power of attorney and
    /// the seal certificate) or `refused` (staff refused it on the documents; one staff approve reads
    /// `joined`).
    pub state: String,
    /// When it was claimed (RFC 3339).
    pub claimed_at: String,
    /// When it was decided; none while checking.
    pub decided_at: Option<String>,
}

/// What a business claim asks the tax office, as the certificate writes it (`BusinessClaim` less the token).
#[derive(Debug, Clone, Copy)]
pub struct BusinessClaim<'a> {
    /// The business registration number, ten digits.
    pub business_no: &'a str,
    /// The opening date (`YYYY-MM-DD`).
    pub start_date: &'a str,
    /// The trade name.
    pub trade_name: &'a str,
    /// The business's address.
    pub address: &'a str,
    /// 주업태, as read or written; empty when none. The tax office must confirm it to count.
    pub main_sector: &'a str,
    /// 주종목, as read or written; empty when none.
    pub main_item: &'a str,
    /// A company agent's claim (not the 대표 themself); none when the member is the 대표.
    pub agent: Option<BusinessAgent<'a>>,
    /// A corporation's registration number (법인등록번호); none for a sole proprietor.
    pub corp_no: Option<&'a str>,
}

/// What a business claim came to (`claimBusiness`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BusinessClaimed {
    /// The member represents the business already (200).
    Joined(BusinessMembership),
    /// The tax office confirmed it: checking, or left to staff (202).
    Claimed(BusinessClaimState),
    /// The sign-in has no member, or they left (404).
    NotAMember,
    /// The member has no identity verification on record (403).
    NotVerified,
    /// Refused, and counted against the member's day (422): `invalid`, `identity_refused`, `identity_mismatch`,
    /// `no_match`, `suspended` or `closed`.
    Refused(String),
    /// Refused too often in the last day, office claims counted with them (429).
    TooManyFailures,
    /// The verification agency or the tax office could not answer (503).
    Unavailable,
}

/// What a registration certificate's photo says, read once as it was uploaded (`BusinessCertificate` of the member
/// contract): what the claim's fields are filled with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BusinessCertificateReading {
    /// The certificate's id.
    pub certificate_id: String,
    /// 등록번호, ten digits; none when it was not read.
    pub business_no: Option<String>,
    /// Why no number was read: `no_text` or `no_number`; none when it was.
    pub unread_reason: Option<String>,
    /// 상호 (a corporation's 법인명).
    pub trade_name: Option<String>,
    /// 개업연월일 (`YYYY-MM-DD`).
    pub start_date: Option<String>,
    /// 사업장 소재지.
    pub address: Option<String>,
    /// 업태.
    pub sectors: Vec<String>,
    /// 종목.
    pub items: Vec<String>,
    /// The fields read below the member contract's confidence floor, for the member to check against the photo.
    #[serde(default)]
    pub unsure: Vec<String>,
}

/// What a certificate's upload came to (`uploadBusinessCertificate`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CertificateUploaded {
    /// Kept and read (201).
    Read(BusinessCertificateReading),
    /// The sign-in has no member, or they left (404).
    NotAMember,
    /// Nothing kept (422): `empty`, or `unreadable` (a document Textract cannot read).
    Refused(String),
    /// The member's reads of the day are used up (429).
    TooMany,
    /// Not a JPEG, PNG or PDF (415).
    Unsupported,
    /// Past the member API's size (413).
    TooLarge,
    /// The reader could not answer (503).
    Unavailable,
}

/// An office's current invite code, as its representative sees it (`BrokerageInvite` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokerageInvite {
    /// The brokerage's id.
    pub brokerage_id: String,
    /// Eight letters; a remade code ends the one before.
    pub code: String,
    /// When the code was made (RFC 3339).
    pub made_at: String,
    /// When the code ends (RFC 3339): the representative's next look after it makes a new one.
    pub expires_at: String,
}

/// One of an office's people now, as its representative sees them (`OfficeMember`): no name, a masked email.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficeMember {
    /// The member's id.
    pub member_id: String,
    /// `representative`, `broker` or `assistant`.
    pub role: String,
    /// When the place became what it is (RFC 3339).
    pub since: String,
    /// The masked email (`k***@g***.com`), when the member has one.
    pub contact_hint: Option<String>,
}

/// What a representative's change of one of their people came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfficeMemberChanged {
    /// The member's place now, in the role set.
    Set(BrokerageMembership),
    /// The member is out of the office.
    Removed,
    /// Not a role a representative gives.
    Invalid,
    /// The caller does not represent the office.
    NotRepresentative,
    /// The office has no such member now, other than its representative.
    NoMember,
}

/// The office an invite code names, for the member to confirm before they join (`InvitedBrokerage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitedBrokerage {
    /// The brokerage's id.
    pub brokerage_id: String,
    /// The roster's name of the office, when the roster holds it.
    pub office_name: Option<String>,
}

/// What reading an invite code came to (`invitedBrokerage`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerageInvited {
    /// The office the code names (200).
    Office(InvitedBrokerage),
    /// The sign-in has no member, or they left (404).
    NotAMember,
    /// Refused too often in the last day (429).
    TooManyFailures,
    /// No office's current code is this one, counted against the member's day (422 `unknown_invite`).
    Unknown,
}

/// The member a sign-in is (`MemberRef` of the member contract): no personal value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRef {
    /// The member's id.
    pub member_id: String,
    /// Whether they hold an identity verification: an old Gongzzang member imported without a CI does not, and
    /// verifies once at their next sign-in.
    pub identity_verified: bool,
}

/// What recording a member's identity verification came to (`recordIdentityVerification`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityRecorded {
    /// The member holds the verification (204).
    Verified,
    /// Another member holds it: this sign-in's logins are theirs now and this member left; sign in again (409
    /// `linked`).
    Linked,
    /// The member who holds it left and is being erased; a day later (409 `leaving`).
    Leaving,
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

/// What a brokerage claim or a join by an invite code came to (`claimBrokerage`'s and `joinBrokerage`'s answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerageClaimed {
    /// The member holds the place now (200).
    Joined(BrokerageMembership),
    /// The sign-in has no member, or they left (404).
    NotAMember,
    /// The member has no identity verification on record (403).
    NotVerified,
    /// Refused, and counted against the member's day (422): `invalid`, `identity_refused`,
    /// `identity_mismatch`, `no_match`, `office_not_open`, `not_representative` (a claim by one the roster lists
    /// in the office but not as its 대표) or `unknown_invite` (a join by a code no office holds now).
    Refused(String),
    /// Refused too often in the last day (429).
    TooManyFailures,
    /// Found only in the live register; the roster takes the office in a day or two (409).
    OfficeNotInRoster,
    /// The verification agency or the roster could not answer (503).
    Unavailable,
}

/// What a sign-up came to (`signUp`'s answers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignedUp {
    /// A new member (201).
    Created,
    /// This sign-in already is a member (409).
    AlreadyMember,
    /// The verification's member exists: this sign-in is linked to them, and the next sign-in is that member (409
    /// `linked`).
    Linked,
    /// That member left and is being erased; they may sign up the next day (409 `leaving`).
    Leaving,
    /// The verification agency did not take the token: forged, reused or expired (422).
    IdentityRefused,
    /// The verification agency or the sign-in directory could not be reached, or is not set up yet (503).
    Unavailable,
}

/// A terms version (`ConsentTerms` of the member contract).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentTerms {
    /// The version's id.
    pub terms_id: String,
    /// `terms_of_service`, `privacy_policy` (required), `third_party` or `marketing` (optional).
    pub kind: String,
    /// The title.
    pub title: String,
    /// The day it takes effect.
    pub effective_from: String,
    /// A major change, asked again of every member.
    pub major: bool,
    /// The full text (Markdown).
    pub body: String,
    /// The recipients of a third-party version.
    pub recipients: Vec<serde_json::Value>,
    /// The right to refuse.
    pub refusal_right: String,
    /// What refusing costs.
    pub refusal_consequence: String,
}

/// What a consent or a withdrawal came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Consented {
    /// Recorded (201).
    Recorded,
    /// No such version, or a consent to one that is not current (422).
    NotCurrent,
    /// A withdrawal from a required kind: only leaving ends it (409).
    Required,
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
/// What a call sends.
#[derive(Clone, Copy)]
enum CallBody<'a> {
    /// A JSON document.
    Json(&'a serde_json::Value),
    /// A file as its media type (a certificate's photo).
    Bytes(&'a str, &'a [u8]),
}

struct Call<'a> {
    operation: &'static str,
    method: Method,
    path: &'a str,
    query: &'a [(&'a str, String)],
    token: &'a str,
    body: Option<CallBody<'a>>,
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
            let request = self.client.request(method.clone(), url);
            // A public read (the terms) goes without a sign-in.
            let request = if token.is_empty() {
                request
            } else {
                request.bearer_auth(token)
            };
            let request = match body {
                Some(CallBody::Json(body)) => request.json(body),
                Some(CallBody::Bytes(media_type, bytes)) => request
                    .header(reqwest::header::CONTENT_TYPE, media_type)
                    .body(bytes.to_vec()),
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

    /// The businesses the member `token` signs in as represents now; none when they have not signed up.
    ///
    /// # Errors
    /// The call failed or the token was refused.
    pub async fn businesses(&self, token: &str) -> Result<Vec<BusinessMembership>, MemberApiError> {
        let response = self
            .send(Call {
                operation: "businesses",
                method: Method::GET,
                path: "v1/members/me/businesses",
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        Self::json(response).await
    }

    /// The member `token` signs in as and whether they hold an identity verification, or `None` when they have not
    /// signed up (or left).
    ///
    /// # Errors
    /// The call failed or the token was refused.
    pub async fn member_ref(&self, token: &str) -> Result<Option<MemberRef>, MemberApiError> {
        let response = self
            .send(Call {
                operation: "member_ref",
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
        Ok(Some(Self::json(response).await?))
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
        #[derive(Deserialize)]
        struct Outcome {
            result: String,
        }
        let body = serde_json::json!({ "identity_token": identity_token });
        let response = self
            .send(Call {
                operation: "record_identity",
                method: Method::POST,
                path: "v1/members/me/identity",
                query: &[],
                token,
                body: Some(CallBody::Json(&body)),
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::NO_CONTENT => Ok(IdentityRecorded::Verified),
            StatusCode::NOT_FOUND => Ok(IdentityRecorded::NotAMember),
            StatusCode::SERVICE_UNAVAILABLE => Ok(IdentityRecorded::Unavailable),
            StatusCode::CONFLICT => Ok(
                match Self::decode::<Outcome>(response).await?.result.as_str() {
                    "linked" => IdentityRecorded::Linked,
                    _ => IdentityRecorded::Leaving,
                },
            ),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(IdentityRecorded::Refused(
                Self::decode::<Outcome>(response).await?.result,
            )),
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
                body: Some(CallBody::Json(&body)),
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

    /// The member `token` signs in as's newest business claims, the newest first; none when they have not signed up.
    ///
    /// # Errors
    /// The call failed or the token was refused.
    pub async fn business_claims(
        &self,
        token: &str,
    ) -> Result<Vec<BusinessClaimState>, MemberApiError> {
        let response = self
            .send(Call {
                operation: "business_claims",
                method: Method::GET,
                path: "v1/members/me/business-claims",
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(Vec::new());
        }
        Self::json(response).await
    }

    /// Claims the business `claim` names for the member `token` signs in as, by the identity verification
    /// `identity_token` names: its name is compared with the tax office's 대표 and never kept, and the trade name and
    /// the address must be the certificate's. Sent once: the token may be good for one redemption.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn claim_business(
        &self,
        token: &str,
        claim: &BusinessClaim<'_>,
        identity_token: &str,
    ) -> Result<BusinessClaimed, MemberApiError> {
        #[derive(Deserialize)]
        struct Refusal {
            result: String,
        }
        let mut body = serde_json::json!({
            "business_no": claim.business_no,
            "start_date": claim.start_date,
            "trade_name": claim.trade_name,
            "address": claim.address,
            "main_sector": claim.main_sector,
            "main_item": claim.main_item,
            "identity_token": identity_token,
        });
        if let Some(corp_no) = claim.corp_no {
            body["corp_no"] = serde_json::json!(corp_no);
        }
        if let Some(agent) = claim.agent {
            body["agent"] = serde_json::json!({
                "representative_name": agent.representative_name,
                "power_of_attorney": agent.power_of_attorney,
                "seal_certificate": agent.seal_certificate,
            });
        }
        let response = self
            .send(Call {
                operation: "claim_business",
                method: Method::POST,
                path: "v1/members/me/businesses",
                query: &[],
                token,
                body: Some(CallBody::Json(&body)),
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::OK => Ok(BusinessClaimed::Joined(Self::decode(response).await?)),
            StatusCode::ACCEPTED => Ok(BusinessClaimed::Claimed(Self::decode(response).await?)),
            StatusCode::NOT_FOUND => Ok(BusinessClaimed::NotAMember),
            StatusCode::FORBIDDEN => Ok(BusinessClaimed::NotVerified),
            StatusCode::TOO_MANY_REQUESTS => Ok(BusinessClaimed::TooManyFailures),
            StatusCode::SERVICE_UNAVAILABLE => Ok(BusinessClaimed::Unavailable),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(BusinessClaimed::Refused(
                Self::decode::<Refusal>(response).await?.result,
            )),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// Uploads the member `token` signs in as's photo of their registration certificate (`bytes`, as `media_type`):
    /// the member API keeps it and reads it once. Sent once: each read is paid.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn upload_business_certificate(
        &self,
        token: &str,
        media_type: &str,
        bytes: &[u8],
    ) -> Result<CertificateUploaded, MemberApiError> {
        #[derive(Deserialize)]
        struct Refusal {
            result: String,
        }
        let response = self
            .send(Call {
                operation: "upload_business_certificate",
                method: Method::POST,
                path: "v1/members/me/business-certificates",
                query: &[],
                token,
                body: Some(CallBody::Bytes(media_type, bytes)),
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::CREATED => Ok(CertificateUploaded::Read(Self::decode(response).await?)),
            StatusCode::NOT_FOUND => Ok(CertificateUploaded::NotAMember),
            StatusCode::TOO_MANY_REQUESTS => Ok(CertificateUploaded::TooMany),
            StatusCode::UNSUPPORTED_MEDIA_TYPE => Ok(CertificateUploaded::Unsupported),
            StatusCode::PAYLOAD_TOO_LARGE => Ok(CertificateUploaded::TooLarge),
            StatusCode::SERVICE_UNAVAILABLE => Ok(CertificateUploaded::Unavailable),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(CertificateUploaded::Refused(
                Self::decode::<Refusal>(response).await?.result,
            )),
            status => Err(MemberApiError::Status(status)),
        }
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
                body: Some(CallBody::Json(&body)),
                retry: false,
            })
            .await?;
        Self::claimed(response).await
    }

    /// What a claim's or a join's answer says.
    async fn claimed(response: reqwest::Response) -> Result<BrokerageClaimed, MemberApiError> {
        #[derive(Deserialize)]
        struct Refusal {
            result: String,
        }
        match response.status() {
            StatusCode::OK => Ok(BrokerageClaimed::Joined(Self::decode(response).await?)),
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

    /// The current invite code of `brokerage_id`, or a new one ending it when `remake`, when the member `token`
    /// signs in as represents it; `None` when they do not.
    ///
    /// # Errors
    /// The call failed, was refused or its answer does not parse.
    pub async fn brokerage_invite(
        &self,
        token: &str,
        brokerage_id: &str,
        remake: bool,
    ) -> Result<Option<BrokerageInvite>, MemberApiError> {
        let path = format!(
            "v1/members/me/brokerages/{}/invite",
            uuid_segment(brokerage_id)?
        );
        let response = self
            .send(Call {
                operation: "brokerage_invite",
                method: if remake { Method::POST } else { Method::GET },
                path: &path,
                query: &[],
                token,
                body: None,
                // A remake retried would end the code the first one made.
                retry: !remake,
            })
            .await?;
        if response.status() == StatusCode::FORBIDDEN {
            return Ok(None);
        }
        Ok(Some(Self::json(response).await?))
    }

    /// The people of `brokerage_id` now, when the member `token` signs in as represents it; `None` when they do not.
    ///
    /// # Errors
    /// The call failed, was refused or its answer does not parse.
    pub async fn office_members(
        &self,
        token: &str,
        brokerage_id: &str,
    ) -> Result<Option<Vec<OfficeMember>>, MemberApiError> {
        let path = format!(
            "v1/members/me/brokerages/{}/members",
            uuid_segment(brokerage_id)?
        );
        let response = self
            .send(Call {
                operation: "office_members",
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

    /// The representative `token` signs in as sets `member_id`'s role in `brokerage_id` (`broker` or `assistant`),
    /// or takes them out when `role` is `None`.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn change_office_member(
        &self,
        token: &str,
        brokerage_id: &str,
        member_id: &str,
        role: Option<&str>,
    ) -> Result<OfficeMemberChanged, MemberApiError> {
        let place = format!(
            "v1/members/me/brokerages/{}/members/{}",
            uuid_segment(brokerage_id)?,
            uuid_segment(member_id)?
        );
        let (path, body) = match role {
            Some(role) => (place, Some(serde_json::json!({ "role": role }))),
            None => (format!("{place}/remove"), None),
        };
        let response = self
            .send(Call {
                operation: "change_office_member",
                method: Method::POST,
                path: &path,
                query: &[],
                token,
                body: body.as_ref().map(CallBody::Json),
                // The same change twice comes to the same place.
                retry: true,
            })
            .await?;
        match response.status() {
            StatusCode::OK => Ok(OfficeMemberChanged::Set(Self::decode(response).await?)),
            StatusCode::NO_CONTENT => Ok(OfficeMemberChanged::Removed),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(OfficeMemberChanged::Invalid),
            StatusCode::FORBIDDEN => Ok(OfficeMemberChanged::NotRepresentative),
            StatusCode::NOT_FOUND => Ok(OfficeMemberChanged::NoMember),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// The office the invite code `code` names, for the member `token` signs in as to confirm.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn invited_brokerage(
        &self,
        token: &str,
        code: &str,
    ) -> Result<BrokerageInvited, MemberApiError> {
        let Some(code) = code_segment(code) else {
            return Ok(BrokerageInvited::Unknown);
        };
        let path = format!("v1/brokerage-invites/{code}");
        let response = self
            .send(Call {
                operation: "invited_brokerage",
                method: Method::GET,
                path: &path,
                query: &[],
                token,
                body: None,
                // A miss counts against the member's day: asked once.
                retry: false,
            })
            .await?;
        match response.status() {
            StatusCode::OK => Ok(BrokerageInvited::Office(Self::decode(response).await?)),
            StatusCode::NOT_FOUND => Ok(BrokerageInvited::NotAMember),
            StatusCode::TOO_MANY_REQUESTS => Ok(BrokerageInvited::TooManyFailures),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(BrokerageInvited::Unknown),
            status => Err(MemberApiError::Status(status)),
        }
    }

    /// The member `token` signs in as joins the office whose invite code is `code`, by the identity verification
    /// `identity_token` names: the roster must list their name there. Sent once: the verification may be good for one
    /// redemption.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn join_brokerage(
        &self,
        token: &str,
        code: &str,
        identity_token: &str,
    ) -> Result<BrokerageClaimed, MemberApiError> {
        let Some(code) = code_segment(code) else {
            return Ok(BrokerageClaimed::Refused("unknown_invite".to_owned()));
        };
        let path = format!("v1/brokerage-invites/{code}/join");
        let body = serde_json::json!({ "identity_token": identity_token });
        let response = self
            .send(Call {
                operation: "join_brokerage",
                method: Method::POST,
                path: &path,
                query: &[],
                token,
                body: Some(CallBody::Json(&body)),
                retry: false,
            })
            .await?;
        Self::claimed(response).await
    }

    /// Signs the person `token` signs in as up, a person with their own contact, by the identity verification
    /// `identity_token` names when there is one: one person is one member, so a verification whose member exists
    /// links this sign-in to them. Sent once with a verification, whose token may be good for one redemption.
    ///
    /// # Errors
    /// The call failed or was refused.
    pub async fn sign_up(
        &self,
        token: &str,
        name: Option<&str>,
        email: Option<&str>,
        identity_token: &str,
    ) -> Result<SignedUp, MemberApiError> {
        #[derive(Deserialize)]
        struct Outcome {
            result: Option<String>,
        }
        let body = serde_json::json!({
            "kind": "person",
            "contact": { "name": name, "email": email },
            "identity_token": identity_token,
        });
        let response = self
            .send(Call {
                operation: "sign_up",
                method: Method::POST,
                path: "v1/members/me",
                query: &[],
                token,
                body: Some(CallBody::Json(&body)),
                retry: false,
            })
            .await?;
        let status = response.status();
        let result = if status == StatusCode::CONFLICT {
            response
                .json::<Outcome>()
                .await
                .ok()
                .and_then(|outcome| outcome.result)
        } else {
            None
        };
        signed_up(status, result.as_deref())
    }

    /// The current terms version of each kind, for anyone.
    ///
    /// # Errors
    /// The call failed or its answer does not parse.
    pub async fn current_terms(&self) -> Result<Vec<ConsentTerms>, MemberApiError> {
        let response = self
            .send(Call {
                operation: "consent_terms",
                method: Method::GET,
                path: "v1/consents/terms",
                query: &[],
                token: "",
                body: None,
                retry: true,
            })
            .await?;
        Self::json(response).await
    }

    /// The current versions the member `token` signs in as has yet to answer: asked at sign-in.
    ///
    /// # Errors
    /// The call failed, was refused or its answer does not parse.
    pub async fn pending_terms(&self, token: &str) -> Result<Vec<ConsentTerms>, MemberApiError> {
        let response = self
            .send(Call {
                operation: "pending_consent_terms",
                method: Method::GET,
                path: "v1/members/me/consents/pending",
                query: &[],
                token,
                body: None,
                retry: true,
            })
            .await?;
        Self::json(response).await
    }

    /// The member `token` signs in as consents to the current version `terms_id`, or withdraws from it.
    ///
    /// # Errors
    /// The call failed.
    pub async fn consent(
        &self,
        token: &str,
        terms_id: &str,
        given: bool,
    ) -> Result<Consented, MemberApiError> {
        let body = serde_json::json!({ "terms_id": terms_id, "given": given });
        let response = self
            .send(Call {
                operation: "consent",
                method: Method::POST,
                path: "v1/members/me/consents",
                query: &[],
                token,
                body: Some(CallBody::Json(&body)),
                retry: true,
            })
            .await?;
        match response.status() {
            StatusCode::CREATED => Ok(Consented::Recorded),
            StatusCode::UNPROCESSABLE_ENTITY => Ok(Consented::NotCurrent),
            StatusCode::CONFLICT => Ok(Consented::Required),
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
/// An invite code as a path segment, when it can be one: letters, digits, spaces aside and dashes, as a member types it.
fn code_segment(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|letter| !letter.is_whitespace())
        .collect();
    ((1..=32).contains(&code.len())
        && code
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'))
    .then_some(code)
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

/// What the member service's answer to a sign-up means; a 503 is an answer only when a verification went with it.
fn signed_up(status: StatusCode, result: Option<&str>) -> Result<SignedUp, MemberApiError> {
    match status {
        StatusCode::CREATED => Ok(SignedUp::Created),
        StatusCode::CONFLICT => Ok(match result {
            Some("linked") => SignedUp::Linked,
            Some("leaving") => SignedUp::Leaving,
            _ => SignedUp::AlreadyMember,
        }),
        StatusCode::UNPROCESSABLE_ENTITY => Ok(SignedUp::IdentityRefused),
        StatusCode::SERVICE_UNAVAILABLE => Ok(SignedUp::Unavailable),
        status => Err(MemberApiError::Status(status)),
    }
}

#[cfg(test)]
mod tests {
    use reqwest::StatusCode;

    use super::{code_segment, signed_up, uuid_segment, MemberApiClient, SignedUp};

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
    fn an_invite_code_is_one_path_segment_as_typed() {
        assert_eq!(code_segment(" k7qm-2xrd ").as_deref(), Some("k7qm-2xrd"));
        assert_eq!(code_segment("K7QM 2XRD").as_deref(), Some("K7QM2XRD"));
        assert_eq!(code_segment("../me"), None);
        assert_eq!(code_segment("a?b"), None);
        assert_eq!(code_segment(""), None);
    }

    #[test]
    fn a_sign_up_answer_reads_linked_and_leaving_and_a_503_as_no_agency() {
        let read = |status, result| signed_up(status, result).ok();
        assert_eq!(read(StatusCode::CREATED, None), Some(SignedUp::Created));
        assert_eq!(
            read(StatusCode::CONFLICT, None),
            Some(SignedUp::AlreadyMember)
        );
        assert_eq!(
            read(StatusCode::CONFLICT, Some("linked")),
            Some(SignedUp::Linked)
        );
        assert_eq!(
            read(StatusCode::CONFLICT, Some("leaving")),
            Some(SignedUp::Leaving)
        );
        assert_eq!(
            read(StatusCode::UNPROCESSABLE_ENTITY, None),
            Some(SignedUp::IdentityRefused)
        );
        assert_eq!(
            read(StatusCode::SERVICE_UNAVAILABLE, None),
            Some(SignedUp::Unavailable)
        );
        assert_eq!(read(StatusCode::BAD_REQUEST, None), None);
    }
}
