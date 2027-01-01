//! A stand-in for the token issuer: its discovery document and keys, and the tokens it signs, of people and of roles.

use std::sync::OnceLock;

use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use wiremock::{
    matchers::{body_string_contains, method, path},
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
    use base64::Engine as _;

    let roles: serde_json::Map<String, Value> = roles
        .iter()
        .map(|role| ((*role).to_owned(), json!({ "1": "example.test" })))
        .collect();
    let name = staff_name.map(|name| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(name));
    signed(
        issuer,
        audience,
        subject,
        300,
        json!({
            "urn:zitadel:iam:org:project:roles": roles,
            "urn:zitadel:iam:user:metadata": { "staff_name": name },
        }),
    )
}

/// The token AWS, standing in as `issuer`, signs for `role` to show `audience`; it ends in `lasts_s` seconds.
///
/// # Errors
/// The token cannot be signed.
pub fn role_token(issuer: &str, audience: &str, role: &str, lasts_s: i64) -> TestResult<String> {
    signed(issuer, audience, role, lasts_s, json!({}))
}

fn signed(
    issuer: &str,
    audience: &str,
    subject: &str,
    lasts_s: i64,
    mut claims: Value,
) -> TestResult<String> {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(KID.to_owned());
    let now = chrono::Utc::now().timestamp();
    for (name, value) in [
        ("jti", json!("synthetic")),
        ("sub", json!(subject)),
        ("iss", json!(issuer)),
        ("aud", json!(audience)),
        ("iat", json!(now.min(now + lasts_s))),
        ("exp", json!(now + lasts_s)),
    ] {
        claims[name] = value;
    }
    Ok(encode(&header, &claims, &key().encoding)?)
}

/// A client of the AWS that `server` stands in for, which gives this service's role `token` for `lasts_s` seconds.
pub async fn role_tokens(server: &MockServer, token: &str, lasts_s: i64) -> aws_sdk_sts::Client {
    let until = (chrono::Utc::now() + chrono::Duration::seconds(lasts_s)).to_rfc3339();
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_string_contains("Action=GetWebIdentityToken"))
        .respond_with(ResponseTemplate::new(200).set_body_string(format!(
            "<GetWebIdentityTokenResponse xmlns=\"https://sts.amazonaws.com/doc/2011-06-15/\"><GetWebIdentityTokenResult>\
             <WebIdentityToken>{token}</WebIdentityToken><Expiration>{until}</Expiration>\
             </GetWebIdentityTokenResult></GetWebIdentityTokenResponse>"
        )))
        .mount(server)
        .await;
    aws_sdk_sts::Client::from_conf(
        aws_sdk_sts::Config::builder()
            .behavior_version(aws_sdk_sts::config::BehaviorVersion::latest())
            .region(aws_sdk_sts::config::Region::new("ap-northeast-2"))
            .endpoint_url(server.uri())
            .credentials_provider(aws_sdk_sts::config::Credentials::new(
                "synthetic",
                "synthetic",
                None,
                None,
                "test",
            ))
            .build(),
    )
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
