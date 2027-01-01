//! Loopback-only checks that a whole-object read survives a body that breaks after its
//! headers. No environment credentials or external endpoints are used.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use aws_credential_types::Credentials;
use aws_sdk_s3::config::{retry::RetryConfig, BehaviorVersion, Region};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const BODY: &[u8] = b"hello world";

/// What the fixture server answers a request with: its status, its tag, the length it declares and the bytes it sends
/// before it closes.
pub(super) type Answer = (&'static str, String, usize, Vec<u8>);

/// Answers every request with what `answer` makes of its place (the first is 0) and its head. Counts the requests.
pub(super) async fn serve_with(
    answer: impl Fn(usize, &str) -> Answer + Send + 'static,
) -> TestResult<(String, Arc<AtomicUsize>)> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let requests = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&requests);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = Vec::new();
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let mut buffer = [0; 4096];
                match socket.read(&mut buffer).await {
                    Ok(0) | Err(_) => break,
                    Ok(count) => request.extend_from_slice(&buffer[..count]),
                }
            }
            let seen = counted.fetch_add(1, Ordering::SeqCst);
            let (status, tag, length, body) = answer(seen, &String::from_utf8_lossy(&request));
            let head = format!(
                "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nETag: \"{tag}\"\r\nContent-Length: {length}\r\n\r\n"
            );
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(&body).await;
            let _ = socket.shutdown().await;
        }
    });
    Ok((endpoint, requests))
}

/// Serves GETs of `BODY`: the first `broken` answers send the headers and three bytes of the
/// body, then close; the rest send it whole. Counts the requests.
pub(super) async fn serve(broken: usize) -> TestResult<(String, Arc<AtomicUsize>)> {
    serve_with(move |seen, _| {
        let sent = if seen < broken { &BODY[..3] } else { BODY };
        ("200 OK", format!("v{seen}"), BODY.len(), sent.to_vec())
    })
    .await
}

/// The read-retry policy with millisecond waits, so a test of the bounded attempts takes no time.
pub(super) fn fast_policy() -> read_retry::R2ReadPolicy {
    read_retry::R2ReadPolicy {
        max_attempts: 5,
        min_wait: std::time::Duration::from_millis(2),
        max_wait: std::time::Duration::from_millis(8),
    }
}

pub(super) fn storage(endpoint: String) -> R2ObjectStorage {
    let config = aws_sdk_s3::Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .region(Region::new("auto"))
        .endpoint_url(endpoint)
        .force_path_style(true)
        .retry_config(RetryConfig::disabled())
        .credentials_provider(Credentials::new(
            "local-access",
            "local-secret",
            None,
            None,
            "fixture",
        ))
        .build();
    R2ObjectStorage {
        client: aws_sdk_s3::Client::from_conf(config),
        bucket_name: "bucket".to_owned(),
        namespace: crate::object_storage::R2KeyNamespace::Production,
        read_policy: fast_policy(),
    }
}

#[tokio::test]
async fn a_body_that_breaks_once_is_read_again_whole() -> TestResult {
    let (endpoint, requests) = serve(1).await?;
    let bytes = storage(endpoint)
        .get_object_bytes("packs/g2/9999900000.pack")
        .await?;
    assert_eq!(bytes, BODY);
    assert_eq!(
        requests.load(Ordering::SeqCst),
        2,
        "one broken body, one retry"
    );
    Ok(())
}

#[tokio::test]
async fn a_body_that_keeps_breaking_fails_after_the_bounded_attempts() -> TestResult {
    let (endpoint, requests) = serve(usize::MAX).await?;
    let error = storage(endpoint)
        .get_object_bytes("packs/g2/9999900000.pack")
        .await
        .err()
        .ok_or("a body that never arrived whole was returned")?;
    assert!(
        error.to_string().contains("failed to read R2 object body"),
        "{error}"
    );
    assert_eq!(requests.load(Ordering::SeqCst), fast_policy().max_attempts);
    Ok(())
}

#[tokio::test]
async fn a_versioned_read_retried_returns_the_bytes_and_tag_of_one_answer() -> TestResult {
    let (endpoint, requests) = serve(1).await?;
    let (bytes, e_tag) = storage(endpoint)
        .get_object_bytes_and_e_tag("serving/manifest.json")
        .await?;
    assert_eq!(bytes, BODY);
    assert_eq!(e_tag, "\"v1\"", "the tag of the answer whose body arrived");
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    Ok(())
}

/// `BODY` from the byte a request's `Range` names, one byte of it before the connection closes. The object is replaced
/// after `kept` requests: an `If-Match` of the version before is refused.
async fn serve_byte_by_byte(kept: usize) -> TestResult<(String, Arc<AtomicUsize>)> {
    serve_with(move |seen, head| {
        let tag = if seen < kept { "v1" } else { "v2" }.to_owned();
        if head.contains("if-match:") && !head.contains(&format!("if-match: \"{tag}\"")) {
            return ("412 Precondition Failed", tag, 0, Vec::new());
        }
        let from = head
            .split("range: bytes=")
            .nth(1)
            .and_then(|range| range.split('-').next()?.parse::<usize>().ok())
            .unwrap_or_default();
        let left = &BODY[from..];
        ("206 Partial Content", tag, left.len(), left[..1].to_vec())
    })
    .await
}

/// Each answer gives one byte and breaks: more breaks than the policy has attempts, and every one moved the file on.
#[tokio::test]
async fn a_download_goes_on_from_the_last_byte_it_wrote() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("file.zip");
    let (endpoint, requests) = serve_byte_by_byte(usize::MAX).await?;
    let size = storage(endpoint).download("bronze/file.zip", &path).await?;
    assert_eq!((size, std::fs::read(&path)?.as_slice()), (11, BODY));
    assert_eq!(requests.load(Ordering::SeqCst), BODY.len());
    Ok(())
}

#[tokio::test]
async fn a_download_of_an_object_replaced_on_the_way_is_refused() -> TestResult {
    let directory = tempfile::tempdir()?;
    let (endpoint, requests) = serve_byte_by_byte(1).await?;
    let error = storage(endpoint)
        .download("bronze/file.zip", &directory.path().join("file.zip"))
        .await
        .err()
        .ok_or("two versions were written into one file")?;
    assert!(error.to_string().contains("bytes=1-"), "{error}");
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn a_download_of_an_empty_object_is_an_empty_file() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("file.json");
    let (endpoint, requests) =
        serve_with(|_, _| ("200 OK", "v1".to_owned(), 0, Vec::new())).await?;
    let size = storage(endpoint)
        .download("bronze/file.json", &path)
        .await?;
    assert_eq!((size, std::fs::read(&path)?.len()), (0, 0));
    assert_eq!(requests.load(Ordering::SeqCst), 1);
    Ok(())
}
