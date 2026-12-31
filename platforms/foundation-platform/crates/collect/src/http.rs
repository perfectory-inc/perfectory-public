//! The one HTTP client of a source: its name, its timeout, its pace, and what is asked again.

use std::{future::Future, sync::OnceLock, time::Duration};

use anyhow::{anyhow, Context};
use bytes::Bytes;
use collection_domain::CollectionError;
use outbound_http_infrastructure::{
    execute_paced, redact_transport_error, AttemptError, OutboundHttpError, ProviderRate,
    ResilienceAudit, ResilienceCtx, ResiliencePolicy, DATA_GO_KR_FILE,
};
use reqwest::{header::HeaderMap, redirect::Policy, RequestBuilder, Response, StatusCode, Url};

use crate::{
    media_store::{spool_response, Spooled},
    spec::{MediaRules, Spec},
};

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
    /// How the files its answers name are asked for.
    files: Option<(reqwest::Client, MediaRules)>,
    stops_when_refused: bool,
    /// What the provider refused the collector.
    refused: OnceLock<String>,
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
            files: match &spec.media {
                Some(rules) => Some((files_client(&spec.user_agent, rules)?, rules.clone())),
                None => None,
            },
            stops_when_refused: spec.stops_when_refused,
            refused: OnceLock::new(),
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
        there(what, self.text_or_gone(what, request).await?)
    }

    /// As [`Self::text`], but with the status of a provider that says there is no such thing.
    ///
    /// # Errors
    /// As [`Self::text`], unless the status is one of [`gone`]'s.
    pub async fn text_or_gone(
        &self,
        what: &str,
        request: RequestBuilder,
    ) -> anyhow::Result<Result<Answer<String>, StatusCode>> {
        let read = |response: Response| async { response.text().await.map_err(|e| lost(what, &e)) };
        self.ask(what, request, read).await
    }

    /// Asks `request`, called `what` in an error, and reads its bytes.
    ///
    /// # Errors
    /// As [`Self::text`].
    pub async fn bytes(&self, what: &str, request: RequestBuilder) -> anyhow::Result<Vec<u8>> {
        Ok(self.answer(what, request).await?.body.into())
    }

    /// As [`Self::bytes`], with the headers.
    ///
    /// # Errors
    /// As [`Self::text`].
    pub async fn answer(
        &self,
        what: &str,
        request: RequestBuilder,
    ) -> anyhow::Result<Answer<Bytes>> {
        let read =
            |response: Response| async { response.bytes().await.map_err(|e| lost(what, &e)) };
        there(what, self.ask(what, request, read).await?)
    }

    /// Whether `url` is on the host the source's files are asked from.
    #[must_use]
    pub fn serves(&self, url: &str) -> bool {
        let host = self.files.as_ref().map(|(_, rules)| rules.host.as_str());
        Url::parse(url).is_ok_and(|url| url.host_str().is_some() && url.host_str() == host)
    }

    /// The file at `url`, written to disk as it comes; the status of a provider that has it no more.
    ///
    /// # Errors
    /// The source's files are not on that host, or as [`Self::text`].
    pub async fn file(&self, url: &str) -> anyhow::Result<Result<Spooled, StatusCode>> {
        let (client, rules) = self
            .files
            .as_ref()
            .filter(|_| self.serves(url))
            .context("the file is not on the provider's host")?;
        let read = |response: Response| async {
            let spooled = spool_response(response, rules.max_file_bytes).await;
            spooled.map_err(|error| match error.downcast_ref::<reqwest::Error>() {
                Some(cut) => lost("a file", cut),
                None => OutboundHttpError::new(format!("{error:#}")).into(),
            })
        };
        let answer = self.ask("a file", client.get(url), read).await?;
        Ok(answer.map(|answer| answer.body))
    }

    /// One attempt is the request, its status and its whole body, at the provider's adaptive rate: a cut body, a 5xx or
    /// a 429 is asked again after a backoff, any other status is not. A provider that refuses who asks ([`refused`]), or
    /// whose every refusal stops the collector, is asked nothing more: not this again, nor what the run asks after it.
    async fn ask<T, Read, Body>(
        &self,
        what: &str,
        request: RequestBuilder,
        read: Read,
    ) -> anyhow::Result<Result<Answer<T>, StatusCode>>
    where
        Read: Fn(Response) -> Body + Send + Sync,
        Body: Future<Output = Result<T, AttemptError>> + Send,
        T: Send,
    {
        if let Some(why) = self.refused.get() {
            return Err(CollectionError::ProviderAcquisitionBlocked(format!(
                "{what} was not asked: {why}"
            ))
            .into());
        }
        let ctx = ResilienceCtx {
            breaker: None,
            policy: &POLICY,
            audit: &self.audit,
        };
        let (request, read) = (&request, &read);
        let answer = execute_paced(&ctx, &self.rate, || async move {
            let request = request.try_clone().ok_or_else(|| {
                OutboundHttpError::new(format!("{what} streams its body and cannot be asked again"))
            })?;
            let response = request.send().await.map_err(|error| lost(what, &error))?;
            let status = response.status();
            if gone(status)
                || refused(status)
                || (self.stops_when_refused && status.is_client_error())
            {
                return Ok(Err(status));
            }
            if !status.is_success() {
                return Err(AttemptError::status(
                    format!("{what} answered HTTP {status}"),
                    status,
                    response.headers(),
                ));
            }
            Ok(Ok(Answer {
                status: status.as_u16(),
                headers: response.headers().clone(),
                body: read(response).await?,
            }))
        })
        .await?;
        match answer {
            Err(status) if refused(status) || self.stops_when_refused => {
                let why = format!("{what} answered HTTP {status}");
                let why = self.refused.get_or_init(|| why);
                Err(CollectionError::ProviderAcquisitionBlocked(why.clone()).into())
            }
            answer => Ok(answer),
        }
    }
}

/// Whether `status` says there is no such thing: any refusal but one of who asks, or of how fast.
fn gone(status: StatusCode) -> bool {
    status.is_client_error() && !refused(status) && !matches!(status.as_u16(), 408 | 429)
}

/// Whether `status` refuses who asks: any other request, or the same one later, only meets it again.
const fn refused(status: StatusCode) -> bool {
    matches!(status.as_u16(), 401 | 403 | 407)
}

fn there<T>(what: &str, answer: Result<Answer<T>, StatusCode>) -> anyhow::Result<Answer<T>> {
    answer.map_err(|status| anyhow!("{what} answered HTTP {status}"))
}

/// A request or a body that was cut, as one attempt's outcome.
fn lost(what: &str, error: &reqwest::Error) -> AttemptError {
    AttemptError::transport(
        format!("{what} failed: {}", redact_transport_error(error)),
        error,
    )
}

/// The client of a source's files. A file may take as long as its bytes keep coming: six large ones at once on a narrow way
/// out each take minutes. A redirect cannot send it off their host either.
///
/// # Errors
/// The client cannot be built.
pub(crate) fn files_client(
    user_agent: &str,
    rules: &MediaRules,
) -> anyhow::Result<reqwest::Client> {
    let host = rules.host.clone();
    let redirects = Policy::custom(move |hop| {
        let stays = hop.url().host_str() == Some(host.as_str());
        if stays && hop.previous().len() <= 3 {
            hop.follow()
        } else {
            hop.stop()
        }
    });
    reqwest::Client::builder()
        .user_agent(user_agent)
        .read_timeout(Duration::from_secs(rules.timeout_seconds))
        .redirect(redirects)
        .build()
        .context("failed to build the client of the files")
}

#[cfg(test)]
mod tests {
    use foundation_publisher_core::provider_outcome::is_stop;
    use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::sources;

    #[tokio::test]
    async fn a_provider_that_refused_once_is_asked_nothing_more_in_the_run() -> anyhow::Result<()> {
        for status in [401_u16, 403, 407] {
            let site = MockServer::start().await;
            Mock::given(any())
                .respond_with(ResponseTemplate::new(status))
                .expect(1)
                .mount(&site)
                .await;
            let http = Http::new(&sources::named("code-go-kr")?.0, &site.uri())?;
            for what in ["one dataset", "the next"] {
                let error = http.text(what, http.get("/")).await.err();
                let error = error.context("the provider refused")?;
                assert!(is_stop(&error), "{error:#}");
            }
        }
        Ok(())
    }

    /// The way out was narrow and six files came at once: a file is given up when nothing of it comes, not when it is long.
    #[tokio::test]
    async fn a_file_is_waited_for_while_its_bytes_keep_coming() -> anyhow::Result<()> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let site = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let at = site.local_addr()?;
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = site.accept().await {
                tokio::spawn(async move {
                    let mut asked = [0; 1024];
                    let read = socket.read(&mut asked).await.unwrap_or_default();
                    let stalls = String::from_utf8_lossy(&asked[..read]).starts_with("GET /stalls");
                    let head = b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\n\r\n";
                    let mut sent = socket.write_all(head).await;
                    for _ in 0..4 {
                        let wait = if stalls { 5_000 } else { 400 };
                        tokio::time::sleep(Duration::from_millis(wait)).await;
                        sent = sent.and(socket.write_all(b"x").await);
                    }
                    sent
                });
            }
        });
        let mut rules = sources::named("data-go-kr-onbid")?
            .0
            .media
            .context("media")?;
        rules.timeout_seconds = 1;
        let client = files_client("test", &rules)?;
        let file = async |name: &str| -> anyhow::Result<usize> {
            let answer = client.get(format!("http://{at}/{name}")).send().await?;
            Ok(answer.bytes().await?.len())
        };
        assert_eq!(file("comes").await?, 4);
        assert!(file("stalls").await.is_err());
        Ok(())
    }
}
