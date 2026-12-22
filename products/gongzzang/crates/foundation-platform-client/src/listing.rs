//! The platform listing API: gongzzang keeps no listing of its own. A member's write is passed through with the
//! member's own sign-in token, and the platform's answer comes back as it is (the listing contract is the schema).
//! A call is sent once and never retried: a create is not idempotent, so a retry could make two drafts.

use std::time::Duration;

use reqwest::{header, StatusCode};
use thiserror::Error;

use crate::{parse_foundation_endpoint_url, FoundationEndpointUrlError};

/// How long one write may take before the member is told the platform did not answer.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The platform's answer to a write, passed back to the member as it is.
#[derive(Debug)]
pub struct ListingApiAnswer {
    /// Its status.
    pub status: StatusCode,
    /// Its media type, when it named one.
    pub content_type: Option<String>,
    /// Its body.
    pub body: Vec<u8>,
}

/// Why the listing API's client could not be made.
#[derive(Debug, Error)]
pub enum ListingApiConfigError {
    /// The URL is not a Foundation endpoint.
    #[error(transparent)]
    Endpoint(#[from] FoundationEndpointUrlError),
    /// The HTTP client could not be built.
    #[error("the HTTP client could not be built: {0}")]
    HttpClient(#[from] reqwest::Error),
}

/// Why a write got no answer from the listing API.
#[derive(Debug, Error)]
pub enum ListingApiError {
    /// The URL could not be built.
    #[error("the listing API URL could not be built: {0}")]
    BuildUrl(String),
    /// The call failed or timed out.
    #[error("the listing API could not be reached: {0}")]
    Http(#[from] reqwest::Error),
}

/// The listing API's client.
pub struct ListingApiClient {
    base_url: reqwest::Url,
    /// Every send using this client is owned by `send` below.
    #[allow(clippy::disallowed_types)]
    client: reqwest::Client,
}

impl ListingApiClient {
    /// A client of the listing API at `base_url` (the API edge).
    ///
    /// # Errors
    /// The URL is not a Foundation endpoint, or the HTTP client cannot be built.
    pub fn new(base_url: &str) -> Result<Self, ListingApiConfigError> {
        let base_url = parse_foundation_endpoint_url(base_url)?;
        #[allow(clippy::disallowed_types)]
        let client = reqwest::Client::builder().timeout(TIMEOUT).build()?;
        Ok(Self { base_url, client })
    }

    /// A member's call to the listing API, passed through as the member `token`: `method` at `path` (relative to
    /// the API, `v1/listings/…`), with the JSON `body` when it has one and the `if_match` a write names.
    ///
    /// # Errors
    /// The URL could not be built, or the platform gave no answer in time.
    // A call's parts, each passed through as it came: a struct of them would only be unpacked here.
    #[allow(clippy::too_many_arguments)]
    pub async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        token: &str,
        body: Vec<u8>,
        if_match: Option<&str>,
    ) -> Result<ListingApiAnswer, ListingApiError> {
        let url = self
            .base_url
            .join(path)
            .map_err(|error| ListingApiError::BuildUrl(error.to_string()))?;
        let mut request = self.client.request(method, url).bearer_auth(token);
        if !body.is_empty() {
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(body);
        }
        if let Some(if_match) = if_match {
            request = request.header(header::IF_MATCH, if_match);
        }
        let response = request.send().await?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Ok(ListingApiAnswer {
            status,
            content_type,
            body: response.bytes().await?.to_vec(),
        })
    }
}
