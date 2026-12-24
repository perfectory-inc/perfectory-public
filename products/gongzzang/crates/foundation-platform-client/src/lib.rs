//! Gongzzang's clients of the Foundation Platform APIs: each call carries the member's own sign-in token.

use thiserror::Error;

mod listing;
mod member;

pub use listing::{ListingApiAnswer, ListingApiClient, ListingApiConfigError, ListingApiError};
pub use member::{
    BrokerageClaimed, BrokerageInvite, BrokerageInvited, BrokerageMembership, BusinessAgent,
    BusinessCertificateReading, BusinessClaim, BusinessClaimState, BusinessClaimed,
    BusinessDocumentKept, BusinessMembership, CertificateUploaded, Consent, ConsentAction,
    ConsentTerms, Consented, DocumentUploaded, IdentityRecorded, IdentityVerification,
    IdentityVerificationStarted, InvitedBrokerage, MemberApiClient, MemberApiConfigError,
    MemberApiError, MemberApiHttpError, MemberInterest, MemberNotification, MemberRef,
    OfficeMember, OfficeMemberChanged, SignInAnswer, SignedUp,
};

/// Parses and validates a Foundation Platform endpoint URL.
///
/// Plain HTTP is accepted only for the exact loopback hosts `localhost`,
/// `127.0.0.1` and `::1`, and for the platform's names inside the VPC: `.internal`
/// is reserved for private use, so no public address answers to one. Credentials,
/// query strings, and fragments are rejected so constructors cannot inherit
/// ambiguous request authority or routing metadata.
///
/// # Errors
///
/// Returns [`FoundationEndpointUrlError`] when the endpoint is blank,
/// malformed, insecure, or contains forbidden URL components.
pub fn parse_foundation_endpoint_url(
    endpoint: &str,
) -> Result<reqwest::Url, FoundationEndpointUrlError> {
    let endpoint = endpoint.trim();
    if endpoint.is_empty() {
        return Err(FoundationEndpointUrlError::Empty);
    }

    let mut parsed = reqwest::Url::parse(endpoint)
        .map_err(|source| FoundationEndpointUrlError::Invalid(source.to_string()))?;
    let loopback = matches!(
        parsed.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    );
    let private = parsed
        .host_str()
        .is_some_and(|host| host.ends_with(".internal"));
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && (loopback || private)) {
        return Err(FoundationEndpointUrlError::InsecureTransport);
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(FoundationEndpointUrlError::EmbeddedCredentials);
    }
    if parsed.query().is_some() {
        return Err(FoundationEndpointUrlError::Query);
    }
    if parsed.fragment().is_some() {
        return Err(FoundationEndpointUrlError::Fragment);
    }

    if !parsed.path().ends_with('/') {
        let path = format!("{}/", parsed.path());
        parsed.set_path(&path);
    }
    Ok(parsed)
}

/// Invalid Foundation Platform endpoint configuration.
#[derive(Debug, Error)]
pub enum FoundationEndpointUrlError {
    /// The configured endpoint is blank.
    #[error("Foundation Platform endpoint URL must not be empty")]
    Empty,
    /// The configured endpoint is not a valid absolute URL.
    #[error("Foundation Platform endpoint URL is invalid: {0}")]
    Invalid(String),
    /// The endpoint uses plain HTTP to a host that is neither loopback nor `.internal`.
    #[error(
        "Foundation Platform endpoint URL must use HTTPS except for loopback and .internal hosts"
    )]
    InsecureTransport,
    /// The endpoint embeds user information.
    #[error("Foundation Platform endpoint URL must not contain credentials")]
    EmbeddedCredentials,
    /// The endpoint contains a query string.
    #[error("Foundation Platform endpoint URL must not contain a query")]
    Query,
    /// The endpoint contains a fragment.
    #[error("Foundation Platform endpoint URL must not contain a fragment")]
    Fragment,
}

#[cfg(test)]
mod tests;
