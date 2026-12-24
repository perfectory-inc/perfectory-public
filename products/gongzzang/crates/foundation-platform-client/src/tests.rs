#![allow(clippy::disallowed_types, clippy::expect_used)]

use super::*;

#[test]
fn foundation_endpoint_accepts_https_and_http_to_loopback_or_a_private_name() {
    for (input, expected) in [
        (
            " https://foundation.example/api ",
            "https://foundation.example/api/",
        ),
        ("http://localhost:8080", "http://localhost:8080/"),
        ("http://127.0.0.1:8080", "http://127.0.0.1:8080/"),
        ("http://[::1]:8080", "http://[::1]:8080/"),
        (
            "http://member-api.platform.internal:8080",
            "http://member-api.platform.internal:8080/",
        ),
    ] {
        let parsed = parse_foundation_endpoint_url(input).expect("valid Foundation endpoint");
        assert_eq!(parsed.as_str(), expected);
    }
}

#[test]
fn foundation_endpoint_rejects_insecure_or_ambiguous_urls() {
    for input in [
        "http://foundation.example",
        "http://member-api.internal.example",
        "http://notinternal",
        "https://user:password@foundation.example",
        "https://foundation.example?tenant=other",
        "https://foundation.example#fragment",
    ] {
        assert!(
            parse_foundation_endpoint_url(input).is_err(),
            "endpoint should be rejected: {input}"
        );
    }
}
