//! A stand-in for the token issuer: its discovery document and keys, and the sign-in tokens it signs.

use std::sync::OnceLock;

use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use crate::TestResult;

const KID: &str = "test-key";

/// A signing key made when the tests run, so no private key sits in the repository.
struct TestKey {
    encoding: EncodingKey,
    n: String,
    e: String,
}

#[allow(clippy::expect_used, clippy::panic)]
fn key() -> &'static TestKey {
    use base64::Engine as _;
    static KEY: OnceLock<TestKey> = OnceLock::new();
    KEY.get_or_init(|| {
        let pair = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048)
            .expect("generate an RSA test key");
        let der: aws_lc_rs::encoding::Pkcs8V1Der<'static> =
            aws_lc_rs::encoding::AsDer::as_der(&pair).expect("encode the test key as PKCS#8");
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            base64::engine::general_purpose::STANDARD.encode(der.as_ref())
        );
        let encoding = EncodingKey::from_rsa_pem(pem.as_bytes()).expect("read the test key");
        let jwk = jsonwebtoken::jwk::Jwk::from_encoding_key(&encoding, Algorithm::RS256)
            .expect("test key JWK");
        let jsonwebtoken::jwk::AlgorithmParameters::RSA(rsa) = jwk.algorithm else {
            panic!("an RSA key gives RSA parameters");
        };
        TestKey {
            encoding,
            n: rsa.n,
            e: rsa.e,
        }
    })
}

/// A sign-in token `issuer` gives `subject` for `audience`, holding `roles`.
///
/// # Errors
/// The token cannot be signed.
pub fn token(issuer: &str, audience: &str, subject: &str, roles: &[&str]) -> TestResult<String> {
    named(issuer, audience, subject, roles, None)
}

/// The same of a staff member whom an administrator gave the name `staff_name`.
///
/// # Errors
/// The token cannot be signed.
pub fn named(
    issuer: &str,
    audience: &str,
    subject: &str,
    roles: &[&str],
    staff_name: Option<&str>,
) -> TestResult<String> {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(KID.to_owned());
    let now = chrono::Utc::now().timestamp();
    let roles: serde_json::Map<String, Value> = roles
        .iter()
        .map(|role| ((*role).to_owned(), json!({ "1": "example.test" })))
        .collect();
    Ok(encode(
        &header,
        &json!({ "jti": "synthetic", "sub": subject, "iss": issuer, "aud": audience, "iat": now, "exp": now + 300,
                 "urn:zitadel:iam:org:project:roles": roles, "staff_name": staff_name }),
        &key().encoding,
    )?)
}

/// The issuer, answering until it is dropped.
pub async fn issuer() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/openid-configuration"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({ "jwks_uri": format!("{}/keys", server.uri()) })),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/keys"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "keys": [
            { "kty": "RSA", "use": "sig", "kid": KID, "alg": "RS256", "n": key().n, "e": key().e }
        ] })))
        .mount(&server)
        .await;
    server
}
