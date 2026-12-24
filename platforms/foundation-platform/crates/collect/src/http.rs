//! The one HTTP client of a source: its name, its timeout, its pace, and what is asked again.

use std::{future::Future, time::Duration};

use anyhow::Context;
use outbound_http_infrastructure::{
    execute_paced, redact_transport_error, AttemptError, OutboundHttpError, ProviderRate,
    ResilienceAudit, ResilienceCtx, ResiliencePolicy, DATA_GO_KR_FILE,
};
use reqwest::{header::HeaderMap, RequestBuilder, Response};

use crate::spec::Spec;

/// What is asked again and after how long; the unit tests wait milliseconds, not half a minute.
#[cfg(not(test))]
const POLICY: ResiliencePolicy = DATA_GO_KR_FILE;
#[cfg(test)]
const POLICY: ResiliencePolicy = ResiliencePolicy {
    initial_backoff: Duration::from_millis(1),
    max_backoff: Duration::from_millis(2),
    ..DATA_GO_KR_FILE
};

/// An answer the provider gave with a 2xx status.
pub struct Answer<T> {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: T,
}

/// A source's provider.
pub struct Http {
    client: reqwest::Client,
    base_url: String,
    rate: ProviderRate,
    audit: ResilienceAudit,
}

impl Http {
    /// The provider of `spec`, asked at `base_url` (a test's server stands in for the source's own).
    ///
    /// # Errors
    /// The client cannot be built.
    pub fn new(spec: &Spec, base_url: &str) -> anyhow::Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .user_agent(&spec.user_agent)
                .timeout(Duration::from_secs(spec.request_timeout_seconds))
                .build()
                .context("failed to build the HTTP client")?,
            base_url: base_url.trim_end_matches('/').to_owned(),
            rate: ProviderRate::new(&spec.provider),
            audit: ResilienceAudit::new("collect"),
        })
    }

    pub fn get(&self, path: &str) -> RequestBuilder {
        self.client.get(self.url(path))
    }

    pub fn post(&self, path: &str) -> RequestBuilder {
        self.client.post(self.url(path))
    }

    /// The address of `path`.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// Asks `request`, called `what` in an error, and reads its text.
    ///
    /// # Errors
    /// The provider answers no 2xx, or none at all, after the policy's attempts.
    pub async fn text(
        &self,
        what: &str,
        request: RequestBuilder,
    ) -> anyhow::Result<Answer<String>> {
        self.ask(what, request, Response::text).await
    }

    /// Asks `request`, called `what` in an error, and reads its bytes.
    ///
    /// # Errors
    /// As [`Self::text`].
    pub async fn bytes(&self, what: &str, request: RequestBuilder) -> anyhow::Result<Vec<u8>> {
        let answer = self.ask(what, request, Response::bytes).await?;
        Ok(answer.body.into())
    }

    /// One attempt is the request, its status and its whole body, at the provider's adaptive rate: a cut body, a 5xx or
    /// a 429 is asked again after a backoff, any other status is not.
    async fn ask<T, Read, Body>(
        &self,
        what: &str,
        request: RequestBuilder,
        read: Read,
    ) -> anyhow::Result<Answer<T>>
    where
        Read: Fn(Response) -> Body + Send + Sync,
        Body: Future<Output = reqwest::Result<T>> + Send,
        T: Send,
    {
        let ctx = ResilienceCtx {
            breaker: None,
            policy: &POLICY,
            audit: &self.audit,
        };
        let failed = |error: reqwest::Error| {
            AttemptError::transport(
                format!("{what} failed: {}", redact_transport_error(&error)),
                &error,
            )
        };
        let (request, read, failed) = (&request, &read, &failed);
        let answer = execute_paced(&ctx, &self.rate, || async move {
            let request = request.try_clone().ok_or_else(|| {
                OutboundHttpError::new(format!("{what} streams its body and cannot be asked again"))
            })?;
            let response = request.send().await.map_err(failed)?;
            let status = response.status();
            if !status.is_success() {
                return Err(AttemptError::status(
                    format!("{what} answered HTTP {status}"),
                    status,
                    response.headers(),
                ));
            }
            Ok(Answer {
                status: status.as_u16(),
                headers: response.headers().clone(),
                body: read(response).await.map_err(failed)?,
            })
        })
        .await?;
        Ok(answer)
    }
}
