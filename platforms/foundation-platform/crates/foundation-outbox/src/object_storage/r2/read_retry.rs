//! The one way this crate reads object bytes from R2.
//!
//! The SDK's own retry ends when the response headers arrive. A body that breaks after them (a
//! reset connection, `streaming error`) and a request that never got an answer are asked for again
//! with a new request, after an equal-jitter exponential backoff: half the ceiling fixed, half
//! random, the ceiling doubling from `min_wait` up to `max_wait`. That is the strategy the Spark
//! side's `S3FileIO` settings name (`lakehouse_engine._assemble_catalog_settings`), with the same
//! numbers, so one R2 hiccup costs the same everywhere.
//!
//! A real answer that will not change on asking again (`404`, `412` from an `If-Match`, `403`) is
//! returned at once; `5xx` and `429` that outlived the SDK's adaptive retry are asked again.
//!
//! Every byte read of `R2ObjectStorage` goes through [`read`] (async), [`read_blocking`] (the
//! seekable reader's blocking thread) or [`download`] (an object written to a file as it arrives):
//! whole objects, ranges, versioned reads.

use std::{path::Path, time::Duration};

use aws_sdk_s3::config::http::HttpResponse;
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::operation::get_object::GetObjectOutput;
use tokio::{io::AsyncWriteExt as _, runtime::Handle};

use crate::errors::PublishError;

/// How hard one read tries. Tests use a fast copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct R2ReadPolicy {
    pub max_attempts: usize,
    pub min_wait: Duration,
    pub max_wait: Duration,
}

impl R2ReadPolicy {
    /// `s3.retry.num-retries=10`, `min-wait-ms=200`, `max-wait-ms=30000`: the Spark side's numbers.
    pub const ADR_0102: Self = Self {
        max_attempts: 11,
        min_wait: Duration::from_millis(200),
        max_wait: Duration::from_secs(30),
    };

    /// No second asking.
    pub const ONCE: Self = Self {
        max_attempts: 1,
        min_wait: Duration::ZERO,
        max_wait: Duration::ZERO,
    };

    /// The wait after failed attempt `attempt` (1-based), with `unit` in `[0, 1)` as the random part.
    pub fn delay(&self, attempt: usize, unit: f64) -> Duration {
        let doublings = u32::try_from(attempt.saturating_sub(1))
            .unwrap_or(u32::MAX)
            .min(30);
        let ceiling = self
            .min_wait
            .saturating_mul(1_u32 << doublings)
            .min(self.max_wait);
        let half = ceiling / 2;
        half + half.mul_f64(unit.clamp(0.0, 1.0))
    }
}

/// What one read asks for.
#[derive(Clone, Copy, Debug)]
pub struct ReadRequest<'a> {
    pub key: &'a str,
    pub range: Option<&'a str>,
    pub if_match: Option<&'a str>,
}

/// One whole answer: its bytes and the version they belong to.
#[derive(Debug)]
pub struct ReadAnswer {
    pub bytes: Vec<u8>,
    pub e_tag: Option<String>,
}

enum Attempt {
    Done(ReadAnswer),
    Again(String),
    Final(String),
}

fn target(request: ReadRequest<'_>) -> String {
    request.range.map_or_else(
        || request.key.to_owned(),
        |range| format!("range {} {range}", request.key),
    )
}

/// Whether a request that got no usable answer may be asked again. A request that never reached R2
/// or never heard back may; a real answer may only when it is a server error or a throttle. Reads
/// and writes ask the same question (`write_retry`).
pub(super) fn request_error_is_transient<E>(error: &SdkError<E, HttpResponse>) -> bool
where
    E: std::error::Error + 'static,
{
    // This client's own refusal arrives as a dispatch failure: it will not change.
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = cause {
        if current.is::<super::namespace::NamespaceRefusal>() {
            return false;
        }
        cause = current.source();
    }
    match error {
        SdkError::DispatchFailure(_) | SdkError::TimeoutError(_) | SdkError::ResponseError(_) => {
            true
        }
        SdkError::ServiceError(_) => error
            .raw_response()
            .map(|response| response.status().as_u16())
            .is_some_and(|status| status >= 500 || status == 429),
        _ => false,
    }
}

/// The answer to one request, its body still to come; without one, what became of the attempt.
async fn ask(
    client: &aws_sdk_s3::Client,
    bucket: &str,
    request: ReadRequest<'_>,
) -> Result<GetObjectOutput, Attempt> {
    let mut get = client.get_object().bucket(bucket).key(request.key);
    if let Some(range) = request.range {
        get = get.range(range);
    }
    if let Some(e_tag) = request.if_match {
        get = get.if_match(e_tag);
    }
    get.send().await.map_err(|error| {
        let message = format!("failed to read R2 object {}: {error}", target(request));
        if request_error_is_transient(&error) {
            Attempt::Again(message)
        } else {
            Attempt::Final(message)
        }
    })
}

fn broken_body(request: ReadRequest<'_>, error: &dyn std::error::Error) -> Attempt {
    Attempt::Again(format!(
        "failed to read R2 object body {}: {error}",
        target(request)
    ))
}

async fn attempt(client: &aws_sdk_s3::Client, bucket: &str, request: ReadRequest<'_>) -> Attempt {
    let output = match ask(client, bucket, request).await {
        Ok(output) => output,
        Err(ended) => return ended,
    };
    let e_tag = output.e_tag().map(ToOwned::to_owned);
    match output.body.collect().await {
        Ok(body) => Attempt::Done(ReadAnswer {
            bytes: body.into_bytes().to_vec(),
            e_tag,
        }),
        Err(error) => broken_body(request, &error),
    }
}

/// A number in `[0, 1)` that differs per call, from the standard library's per-instance random keys.
pub(super) fn jitter_unit() -> f64 {
    use std::hash::{BuildHasher as _, Hasher as _};
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
        >> 11;
    #[allow(clippy::cast_precision_loss)]
    let unit = bits as f64 / (1_u64 << 53) as f64;
    unit
}

fn outcome(
    policy: &R2ReadPolicy,
    request: ReadRequest<'_>,
    number: usize,
    result: Attempt,
) -> Result<Option<ReadAnswer>, PublishError> {
    match result {
        Attempt::Done(answer) => Ok(Some(answer)),
        Attempt::Again(message) if number < policy.max_attempts => {
            tracing::warn!(
                key = request.key,
                range = request.range,
                attempt = number,
                max_attempts = policy.max_attempts,
                error = %message,
                "asking R2 again after a transient read failure"
            );
            Ok(None)
        }
        Attempt::Again(message) | Attempt::Final(message) => {
            Err(PublishError::Broadcaster(message))
        }
    }
}

/// Reads one object or range through the policy.
pub async fn read(
    client: &aws_sdk_s3::Client,
    bucket: &str,
    policy: &R2ReadPolicy,
    request: ReadRequest<'_>,
) -> Result<ReadAnswer, PublishError> {
    for number in 1..=policy.max_attempts {
        let result = attempt(client, bucket, request).await;
        if let Some(answer) = outcome(policy, request, number, result)? {
            return Ok(answer);
        }
        tokio::time::sleep(policy.delay(number, jitter_unit())).await;
    }
    Err(PublishError::Broadcaster(format!(
        "R2 read policy allows no attempt for {}",
        target(request)
    )))
}

/// The same, from a blocking thread that owns a runtime handle (the seekable reader). `on_attempt`
/// runs before every request, for the caller's request count.
pub fn read_blocking(
    handle: &Handle,
    client: &aws_sdk_s3::Client,
    bucket: &str,
    policy: &R2ReadPolicy,
    request: ReadRequest<'_>,
    on_attempt: &dyn Fn(),
) -> Result<ReadAnswer, PublishError> {
    for number in 1..=policy.max_attempts {
        on_attempt();
        let result = handle.block_on(attempt(client, bucket, request));
        if let Some(answer) = outcome(policy, request, number, result)? {
            return Ok(answer);
        }
        std::thread::sleep(policy.delay(number, jitter_unit()));
    }
    Err(PublishError::Broadcaster(format!(
        "R2 read policy allows no attempt for {}",
        target(request)
    )))
}

/// Writes one object to the file `path` as its body arrives and returns its size: one request and no
/// more memory than a piece of the body, whatever the size. A body that breaks goes on from the byte
/// after the last one written, of the same version (`If-Match`); bytes that came start the count of
/// attempts again.
pub async fn download(
    client: &aws_sdk_s3::Client,
    bucket: &str,
    policy: &R2ReadPolicy,
    key: &str,
    path: &Path,
) -> Result<u64, PublishError> {
    let unwritten = |error: std::io::Error| {
        PublishError::Infrastructure(format!("failed to write {}: {error}", path.display()))
    };
    let mut file = tokio::fs::File::create(path).await.map_err(unwritten)?;
    let (mut written, mut version, mut number) = (0_u64, None::<String>, 1);
    loop {
        let (range, asked) = (
            (written > 0).then(|| format!("bytes={written}-")),
            version.clone(),
        );
        let request = ReadRequest {
            key,
            range: range.as_deref(),
            if_match: asked.as_deref(),
        };
        let ended = match ask(client, bucket, request).await {
            Ok(mut output) => {
                version = output.e_tag.take();
                loop {
                    match output.body.try_next().await {
                        Ok(Some(bytes)) => {
                            file.write_all(&bytes).await.map_err(unwritten)?;
                            written += bytes.len() as u64;
                            number = 1;
                        }
                        Ok(None) => {
                            file.flush().await.map_err(unwritten)?;
                            return Ok(written);
                        }
                        Err(error) => break broken_body(request, &error),
                    }
                }
            }
            Err(ended) => ended,
        };
        outcome(policy, request, number, ended)?;
        tokio::time::sleep(policy.delay(number, jitter_unit())).await;
        number += 1;
    }
}
