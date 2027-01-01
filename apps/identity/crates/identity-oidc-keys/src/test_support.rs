//! A signing key made when the tests run, so no private key sits in the repository.
//!
//! Until 2026-12-02 five test files carried the same committed RSA private key, its PEM header
//! split by `format!` so the secret scanner saw no `BEGIN PRIVATE KEY` line (W124 found it). The
//! tests now ask for [`rsa_key`]: a 2048-bit key aws-lc-rs generates once per test process.

use std::sync::OnceLock;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use jsonwebtoken::jwk::{AlgorithmParameters, Jwk};
use jsonwebtoken::{Algorithm, EncodingKey};

/// A test signing key and its public half.
pub struct TestRsaKey {
    /// Signs test tokens (RS256).
    pub encoding: EncodingKey,
    /// The public modulus, base64url as a JWK carries it.
    pub n: String,
    /// The public exponent, base64url.
    pub e: String,
}

impl TestRsaKey {
    /// A JWKS document holding this key under `kid`.
    #[must_use]
    pub fn jwks_json(&self, kid: &str) -> serde_json::Value {
        serde_json::json!({
            "keys": [{
                "kty": "RSA",
                "use": "sig",
                "kid": kid,
                "alg": "RS256",
                "n": self.n,
                "e": self.e,
            }]
        })
    }
}

/// The process's test key, generated on first use.
///
/// # Panics
///
/// When aws-lc-rs cannot generate or encode an RSA key, which only a broken build can cause.
#[must_use]
#[allow(clippy::expect_used, clippy::panic)]
pub fn rsa_key() -> &'static TestRsaKey {
    static KEY: OnceLock<TestRsaKey> = OnceLock::new();
    KEY.get_or_init(|| {
        let pair = aws_lc_rs::rsa::KeyPair::generate(aws_lc_rs::rsa::KeySize::Rsa2048)
            .expect("generate an RSA test key");
        let der: aws_lc_rs::encoding::Pkcs8V1Der<'static> =
            aws_lc_rs::encoding::AsDer::as_der(&pair).expect("encode the test key as PKCS#8");
        let bytes: &[u8] = der.as_ref();
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            STANDARD.encode(bytes)
        );
        let encoding = EncodingKey::from_rsa_pem(pem.as_bytes()).expect("read the test key");
        let jwk = Jwk::from_encoding_key(&encoding, Algorithm::RS256).expect("test key JWK");
        let AlgorithmParameters::RSA(rsa) = jwk.algorithm else {
            panic!("an RSA key gives RSA parameters");
        };
        TestRsaKey {
            encoding,
            n: rsa.n,
            e: rsa.e,
        }
    })
}
