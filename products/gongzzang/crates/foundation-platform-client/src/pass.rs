//! The platform's APIs a member calls through gongzzang: listings, claims, memberships and papers. Gongzzang keeps
//! none of them, so a call is passed through with the member's own sign-in token and the platform's answer comes back
//! as it is (the platform's contract is the schema). A call is sent once and never retried: a create is not idempotent.

use std::time::Duration;

use reqwest::{
    header::{self, HeaderMap},
    StatusCode,
};
use thiserror::Error;

use crate::{parse_foundation_endpoint_url, FoundationEndpointUrlError};

/// How long one call may take before the member is told the platform did not answer: a claim asks the tax office,
/// for the new representative and then for each earlier one.
const TIMEOUT: Duration = Duration::from_secs(25);

/// One call to pass through.
#[derive(Debug)]
pub struct PlatformApiCall {
    /// Its method.
    pub method: reqwest::Method,
    /// Its path and query, relative to the API (`v1/listings/…`).
    pub path: String,
    /// The headers that say what the body is.
    pub headers: HeaderMap,
    /// Its body.
    pub body: Vec<u8>,
}

/// The platform's answer to a call, passed back to the member as it is.
#[derive(Debug)]
pub struct PlatformApiAnswer {
    /// Its status.
    pub status: StatusCode,
    /// Its media type, when it named one.
    pub content_type: Option<String>,
    /// Its body.
    pub body: Vec<u8>,
}

/// Why the platform API's client could not be made.
#[derive(Debug, Error)]
pub enum PlatformApiConfigError {
    /// The URL is not a Foundation endpoint.
    #[error(transparent)]
    Endpoint(#[from] FoundationEndpointUrlError),
    /// The HTTP client could not be built.
    #[error("the HTTP client could not be built: {0}")]
    HttpClient(#[from] reqwest::Error),
}

/// Why a call got no answer from the platform API.
#[derive(Debug, Error)]
pub enum PlatformApiError {
    /// The URL could not be built.
    #[error("the platform API URL could not be built: {0}")]
    BuildUrl(String),
    /// The call failed or timed out.
    #[error("the platform API could not be reached: {0}")]
    Http(#[source] reqwest::Error),
}

impl From<reqwest::Error> for PlatformApiError {
    /// Without its URL: a member's query is no log's.
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}

/// The platform API's client.
pub struct PlatformApiClient {
    base_url: reqwest::Url,
    /// Every send using this client is owned by `send` below.
    #[allow(clippy::disallowed_types)]
    client: reqwest::Client,
}

impl PlatformApiClient {
    /// A client of the platform's service at `base_url`.
    ///
    /// # Errors
    /// The URL is not a Foundation endpoint, or the HTTP client cannot be built.
    pub fn new(base_url: &str) -> Result<Self, PlatformApiConfigError> {
        let base_url = parse_foundation_endpoint_url(base_url)?;
        #[allow(clippy::disallowed_types)]
        let client = reqwest::Client::builder().timeout(TIMEOUT).build()?;
        Ok(Self { base_url, client })
    }

    /// A member's `call`, passed through as the member `token`.
    ///
    /// # Errors
    /// The URL could not be built, or the platform gave no answer in time.
    pub async fn send(
        &self,
        call: PlatformApiCall,
        token: &str,
    ) -> Result<PlatformApiAnswer, PlatformApiError> {
        let url = self
            .base_url
            .join(&call.path)
            .map_err(|error| PlatformApiError::BuildUrl(error.to_string()))?;
        let response = self
            .client
            .request(call.method, url)
            .headers(call.headers)
            .bearer_auth(token)
            .body(call.body)
            .send()
            .await?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Ok(PlatformApiAnswer {
            status,
            content_type,
            body: response.bytes().await?.to_vec(),
        })
    }
}
