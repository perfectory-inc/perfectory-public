//! The client's network address, read from one configured source.
//!
//! The rate limiter (`backend_rate_limit`) and the audit context (`http::mutation_ctx`) both read
//! the address here. The source is whatever the front door in front of this API writes, chosen
//! by `CLIENT_IP_SOURCE` and read by `axum-client-ip` 1.3: `CfConnectingIp` behind Cloudflare,
//! `CloudFrontViewerAddress` behind the AWS CDN, `RightmostXForwardedFor` behind one known proxy,
//! `ConnectInfo` with nothing in front (<https://docs.rs/axum-client-ip/1.3.1>). Every source it
//! offers is written by the proxy, or is the rightmost `X-Forwarded-For` entry the nearest proxy
//! appended; none is the caller's own text. The crate's v1 "removed `InsecureClientIp` and
//! related leftmost IP logic", which is the bug this module replaces: the leftmost
//! `X-Forwarded-For` entry is whatever the caller sent, so rotating it opened a new rate-limit
//! budget per request and wrote any address into `audit_log.ip_address`.

use std::net::IpAddr;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum_client_ip::{ClientIp, ClientIpSource};

/// The environment variable that names the front door's address source.
pub const CLIENT_IP_SOURCE_ENV: &str = "CLIENT_IP_SOURCE";

/// Parses a `CLIENT_IP_SOURCE` value (an `axum_client_ip::ClientIpSource` variant name).
///
/// # Errors
///
/// Returns the reason when the value names no source.
pub fn parse_client_ip_source(value: &str) -> Result<ClientIpSource, String> {
    value
        .parse()
        .map_err(|error| format!("{CLIENT_IP_SOURCE_ENV}={value}: {error}"))
}

/// The client address from the configured source, or `None` when the request does not carry it
/// (the header is missing or malformed, or no source was layered on the router).
pub async fn client_address(parts: &mut Parts) -> Option<IpAddr> {
    ClientIp::from_request_parts(parts, &())
        .await
        .ok()
        .map(|ClientIp(ip)| ip)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use axum::http::Request;

    use super::*;

    async fn address(source: ClientIpSource, headers: &[(&str, &str)]) -> Option<IpAddr> {
        let mut request = Request::builder();
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let (mut parts, ()) = request.extension(source).body(()).unwrap().into_parts();
        client_address(&mut parts).await
    }

    #[tokio::test]
    async fn rightmost_x_forwarded_for_ignores_what_the_caller_wrote() {
        let ip = address(
            ClientIpSource::RightmostXForwardedFor,
            &[("x-forwarded-for", "198.51.100.66, 203.0.113.10")],
        )
        .await;
        assert_eq!(ip, Some("203.0.113.10".parse().unwrap()));
    }

    #[tokio::test]
    async fn cf_connecting_ip_ignores_x_forwarded_for() {
        let ip = address(
            ClientIpSource::CfConnectingIp,
            &[
                ("cf-connecting-ip", "203.0.113.10"),
                ("x-forwarded-for", "198.51.100.66"),
            ],
        )
        .await;
        assert_eq!(ip, Some("203.0.113.10".parse().unwrap()));
    }

    #[tokio::test]
    async fn missing_source_header_is_none() {
        let ip = address(
            ClientIpSource::CfConnectingIp,
            &[("x-forwarded-for", "198.51.100.66")],
        )
        .await;
        assert_eq!(ip, None);
    }

    #[test]
    fn source_names_parse_and_unknown_names_fail() {
        assert_eq!(
            parse_client_ip_source("CfConnectingIp").unwrap(),
            ClientIpSource::CfConnectingIp
        );
        assert!(parse_client_ip_source("LeftmostXForwardedFor").is_err());
    }
}
