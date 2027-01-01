//! Conditional GET for the public APIs (RFC 9110 §8.8.3 `ETag`, §13.1.2 `If-None-Match`).
//!
//! Every `200` to a `GET` carries a strong `ETag` of its body and, unless the handler said how long it may be
//! kept, `Cache-Control: no-cache`; a `GET` whose `If-None-Match` names that tag is answered `304 Not Modified`
//! with the same headers and no body. The API edge
//! (`infra/identity-edge/api-edge.mjs`) keeps each body in Cloudflare's cache and asks again with its
//! tag, so the service sends only headers while the answer is unchanged, and a changed answer (a new
//! publish) is a new tag at the next request: nothing to purge, nothing stale. Any other status is
//! `no-store` unless the handler said otherwise, so no error is kept.
//!
//! An answer decided by its address and by data whose edition is known needs no body to be tagged:
//! under [`validate_edition`] a request that names the edition's tag is answered before the handler runs, and a handler
//! that learns the edition only as it is asked does the same with [`in_edition`]. An answer whose
//! headers say which edition it is of goes under [`validate_in`]: with the edition's change its tag changes too.

use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
};
use sha2::{Digest, Sha256};
use std::{fmt::Write as _, future::Future};

/// The largest body tagged: a page of the public APIs is far smaller.
const MOST: usize = 32 * 1024 * 1024;

/// The middleware (`axum::middleware::from_fn(validate)`).
pub async fn validate(request: Request, next: Next) -> Response {
    validate_in("", request, next).await
}

/// [`validate`] for answers that name `edition` in a header: the edge gives a body it keeps with the headers it came
/// with, so the same body is another answer in another edition.
pub async fn validate_in(edition: &str, request: Request, next: Next) -> Response {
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
    let tag = parts
        .headers
        .get(header::ETAG)
        .and_then(|tag| tag.to_str().ok())
        .map_or_else(|| tag(edition, &bytes), str::to_owned);
    set(&mut parts.headers, &tag);
    if asked.as_ref().is_some_and(|asked| names(asked, &tag)) {
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_TYPE);
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::empty());
    }
    Response::from_parts(parts, Body::from(bytes))
}

/// Tags the answer to a `GET` by `edition`, everything but the request's address that decides it, and answers a request
/// that names that tag without running the handler. It goes inside [`validate`].
pub async fn validate_edition(edition: &str, request: Request, next: Next) -> Response {
    if request.method() != Method::GET {
        return next.run(request).await;
    }
    let address = request.uri().clone();
    let asked = request.headers().get(header::IF_NONE_MATCH).cloned();
    in_edition(edition, &address, asked.as_ref(), next.run(request)).await
}

/// The answer `made` makes to a `GET` of `address`, tagged by the two and `edition`, which is everything else that decides
/// it. `made` is not run for a request whose `If-None-Match`, `asked`, names that tag.
///
/// `edition` is what it was before `made` reads: an answer made of newer data than its tag says is only asked
/// for once more, one made of older data would stay.
pub async fn in_edition(
    edition: &str,
    address: &Uri,
    asked: Option<&HeaderValue>,
    made: impl Future<Output = Response>,
) -> Response {
    let tag = tag(edition, format!("\n{address}").as_bytes());
    let mut response = if asked.is_some_and(|asked| names(asked, &tag)) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        made.await
    };
    if matches!(response.status(), StatusCode::OK | StatusCode::NOT_MODIFIED) {
        set(response.headers_mut(), &tag);
    }
    response
}

/// The strong tag of `body` in `edition`: the first half of the SHA-256 of the two, quoted.
fn tag(edition: &str, body: &[u8]) -> String {
    let digest = Sha256::new()
        .chain_update(edition)
        .chain_update(body)
        .finalize();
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
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-cache"));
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
