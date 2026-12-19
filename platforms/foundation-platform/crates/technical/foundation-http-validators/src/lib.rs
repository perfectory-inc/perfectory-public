//! Conditional GET for the public APIs (RFC 9110 §8.8.3 `ETag`, §13.1.2 `If-None-Match`).
//!
//! Every `200` to a `GET` carries a strong `ETag` of its body and `Cache-Control: no-cache`; a `GET`
//! whose `If-None-Match` names that tag is answered `304 Not Modified` with no body. The API edge
//! (`infra/identity-edge/api-edge.mjs`) keeps each body in Cloudflare's cache and asks again with its
//! tag, so the service sends only headers while the answer is unchanged, and a changed answer (a new
//! publish) is a new tag at the next request: nothing to purge, nothing stale. Any other status is
//! `no-store` unless the handler said otherwise, so no error is kept.

use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

/// The largest body tagged: a page of the public APIs is far smaller.
const MOST: usize = 32 * 1024 * 1024;

/// The middleware (`axum::middleware::from_fn(validate)`).
pub async fn validate(request: Request, next: Next) -> Response {
    let get = request.method() == Method::GET;
    let asked = request.headers().get(header::IF_NONE_MATCH).cloned();
    let mut response = next.run(request).await;
    if !get {
        return response;
    }
    if response.status() != StatusCode::OK {
        response
            .headers_mut()
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("no-store"));
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, MOST).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let tag = tag(&bytes);
    set(&mut parts.headers, &tag);
    if asked.as_ref().is_some_and(|asked| names(asked, &tag)) {
        let mut not_modified = Response::new(Body::empty());
        *not_modified.status_mut() = StatusCode::NOT_MODIFIED;
        set(not_modified.headers_mut(), &tag);
        return not_modified;
    }
    Response::from_parts(parts, Body::from(bytes))
}

/// The strong tag of `body`: the first half of its SHA-256, quoted.
fn tag(body: &[u8]) -> String {
    let digest = Sha256::digest(body);
    let mut quoted = String::from("\"");
    for byte in &digest[..16] {
        let _ = write!(quoted, "{byte:02x}");
    }
    quoted.push('"');
    quoted
}

fn set(headers: &mut HeaderMap, tag: &str) {
    if let Ok(value) = HeaderValue::from_str(tag) {
        headers.insert(header::ETAG, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
}

/// Whether `If-None-Match` names `tag`: the weak comparison GET uses (§13.1.2), so a tag the edge
/// weakened (`W/`) still matches.
fn names(asked: &HeaderValue, tag: &str) -> bool {
    asked.to_str().is_ok_and(|asked| {
        asked
            .split(',')
            .map(|one| one.trim().trim_start_matches("W/"))
            .any(|one| one == "*" || one == tag)
    })
}

#[cfg(test)]
mod tests;
