//! Zitadel's signing keys for the identity platform's bearer verifiers: one JWKS cache.
//!
//! The issuer's discovery document names its key set (`jwks_uri`); the set is held as
//! `jsonwebtoken`'s [`JwkSet`] and a token's key comes from [`DecodingKey::from_jwk`]. A set is used
//! for [`JWKS_CACHE_MAX_AGE`]. A `kid` the set does not hold fetches it again at most once per
//! [`UNKNOWN_KID_REFRESH_MIN_INTERVAL`], so a token with a made-up `kid` cannot make every request
//! call the identity provider, and concurrent requests wait for one fetch. Both values are the root
//! contract's (`tools/token-verification.contract.json`); `scripts/guard/one-jwks-verifier.py` holds
//! this file to them and refuses a JWKS fetch anywhere else in the repository.

use std::sync::Arc;
use std::time::Duration;

use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::DecodingKey;
use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};
use tokio::time::Instant;

/// How long a fetched key set is used before it is fetched again.
pub const JWKS_CACHE_MAX_AGE: Duration = Duration::from_secs(300);
/// The least time between two fetches caused by a `kid` the set did not hold.
pub const UNKNOWN_KID_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(30);

/// Why no key came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SigningKeyError {
    /// The issuer's set does not hold this `kid` (also while a recent fetch already missed it).
    UnknownKey,
    /// The set could not be fetched or read; the text keeps every cause.
    Unavailable(String),
}

/// The signing keys of one issuer.
pub struct OidcSigningKeys {
    discovery_url: String,
    http: reqwest::Client,
    timeout: Duration,
    cache: RwLock<Option<CachedKeys>>,
    refresh_gate: Mutex<RefreshState>,
}

#[derive(Clone)]
struct CachedKeys {
    jwks: Arc<JwkSet>,
    fetched_at: Instant,
}

impl CachedKeys {
    fn is_fresh(&self) -> bool {
        self.fetched_at.elapsed() < JWKS_CACHE_MAX_AGE
    }
}

#[derive(Default)]
struct RefreshState {
    last_unknown_kid_refresh: Option<Instant>,
}

#[derive(Deserialize)]
struct OpenIdConfiguration {
    jwks_uri: String,
}

impl OidcSigningKeys {
    /// The keys of `issuer_url`, fetched on first use; each HTTP request may take `timeout`.
    #[must_use]
    pub fn new(issuer_url: &str, timeout: Duration) -> Self {
        Self {
            discovery_url: format!(
                "{}/.well-known/openid-configuration",
                issuer_url.trim_end_matches('/')
            ),
            http: reqwest::Client::new(),
            timeout,
            cache: RwLock::new(None),
            refresh_gate: Mutex::new(RefreshState::default()),
        }
    }

    /// Holds `jwks` as if it had just been fetched (a warm start, or a test's fixed key).
    pub async fn seed(&self, jwks: JwkSet) {
        *self.cache.write().await = Some(CachedKeys {
            jwks: Arc::new(jwks),
            fetched_at: Instant::now(),
        });
    }

    /// The key that verifies a token signed with `kid`.
    ///
    /// # Errors
    ///
    /// [`SigningKeyError::UnknownKey`] when the issuer's set does not hold `kid`;
    /// [`SigningKeyError::Unavailable`] when the set could not be fetched or decoded.
    pub async fn decoding_key(&self, kid: &str) -> Result<DecodingKey, SigningKeyError> {
        let jwks = self.jwks_for_kid(kid).await?;
        let jwk = jwks.find(kid).ok_or(SigningKeyError::UnknownKey)?;
        DecodingKey::from_jwk(jwk).map_err(|error| SigningKeyError::Unavailable(error.to_string()))
    }

    async fn fresh_with_kid(&self, kid: &str) -> Option<Arc<JwkSet>> {
        self.cache
            .read()
            .await
            .as_ref()
            .filter(|cached| cached.is_fresh() && cached.jwks.find(kid).is_some())
            .map(|cached| Arc::clone(&cached.jwks))
    }

    async fn jwks_for_kid(&self, kid: &str) -> Result<Arc<JwkSet>, SigningKeyError> {
        if let Some(jwks) = self.fresh_with_kid(kid).await {
            return Ok(jwks);
        }
        // One fetch at a time: whoever waited here finds the set the fetch before it stored.
        let mut gate = self.refresh_gate.lock().await;
        if let Some(jwks) = self.fresh_with_kid(kid).await {
            return Ok(jwks);
        }
        let held = self.cache.read().await.clone();
        let kid_is_unknown = held
            .as_ref()
            .is_none_or(|cached| cached.jwks.find(kid).is_none());
        if kid_is_unknown
            && gate
                .last_unknown_kid_refresh
                .is_some_and(|last| last.elapsed() < UNKNOWN_KID_REFRESH_MIN_INTERVAL)
        {
            return match held {
                Some(cached) if cached.is_fresh() => Err(SigningKeyError::UnknownKey),
                _ => Err(SigningKeyError::Unavailable(
                    "the issuer's keys were fetched moments ago and could not be read".to_owned(),
                )),
            };
        }
        let fetched = match self.fetch().await {
            Ok(jwks) => Arc::new(jwks),
            Err(error) => {
                if kid_is_unknown {
                    gate.last_unknown_kid_refresh = Some(Instant::now());
                }
                return Err(error);
            }
        };
        if fetched.find(kid).is_none() {
            gate.last_unknown_kid_refresh = Some(Instant::now());
        }
        *self.cache.write().await = Some(CachedKeys {
            jwks: Arc::clone(&fetched),
            fetched_at: Instant::now(),
        });
        drop(gate);
        Ok(fetched)
    }

    async fn fetch(&self) -> Result<JwkSet, SigningKeyError> {
        let configuration = self
            .http
            .get(&self.discovery_url)
            .timeout(self.timeout)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(unavailable)?
            .json::<OpenIdConfiguration>()
            .await
            .map_err(unavailable)?;
        self.http
            .get(configuration.jwks_uri)
            .timeout(self.timeout)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(unavailable)?
            .json::<JwkSet>()
            .await
            .map_err(unavailable)
    }
}

fn unavailable(error: reqwest::Error) -> SigningKeyError {
    SigningKeyError::Unavailable(identity_shared_kernel::errors::with_causes(&error))
}

#[cfg(test)]
mod tests {
    use super::{OidcSigningKeys, SigningKeyError};
    use jsonwebtoken::jwk::JwkSet;
    use serde_json::json;
    use std::error::Error;
    use std::time::Duration;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const MODULUS: &str = "yRE6rHuNR0QbHO3H3Kt2pOKGVhQqGZXInOduQNxXzuKlvQTLUTv4l4sggh5_CYYi_cvI-SXVT9kPWSKXxJXBXd_4LkvcPuUakBoAkfh-eiFVMh2VrUyWyj3MFl0HTVF9KwRXLAcwkREiS3npThHRyIxuy0ZMeZfxVL5arMhw1SRELB8HoGfG_AtH89BIE9jDBHZ9dLelK9a184zAf8LwoPLxvJb3Il5nncqPcSfKDDodMFBIMc4lQzDKL5gvmiXLXB1AGLm8KBjfE8s3L5xqi-yUod-j8MtvIj812dkS4QMiRVN_by2h3ZY8LYVGrqZXZTcgn2ujn8uKjXLZVD5TdQ";

    fn jwks_json(kid: &str) -> serde_json::Value {
        json!({"keys": [{"kty": "RSA", "use": "sig", "kid": kid, "alg": "RS256", "n": MODULUS, "e": "AQAB"}]})
    }

    async fn issuer_serving(kid: &str, expected_key_fetches: u64) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"jwks_uri": format!("{}/keys", server.uri())})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/keys"))
            .respond_with(ResponseTemplate::new(200).set_body_json(jwks_json(kid)))
            .expect(expected_key_fetches)
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn a_known_kid_is_fetched_once_and_then_served_from_the_cache(
    ) -> Result<(), Box<dyn Error>> {
        let server = issuer_serving("k1", 1).await;
        let keys = OidcSigningKeys::new(&server.uri(), Duration::from_secs(5));

        keys.decoding_key("k1")
            .await
            .map_err(|e| format!("{e:?}"))?;
        keys.decoding_key("k1")
            .await
            .map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    /// The 2026-12-02 audit's amplification: a made-up `kid` refetched the issuer's keys on every
    /// request. Many requests with unknown kids inside the minimum interval fetch once.
    #[tokio::test]
    async fn unknown_kids_inside_the_minimum_interval_fetch_the_keys_once(
    ) -> Result<(), Box<dyn Error>> {
        let server = issuer_serving("k1", 1).await;
        let keys = OidcSigningKeys::new(&server.uri(), Duration::from_secs(5));

        for attempt in 0..20 {
            let result = keys.decoding_key(&format!("forged-{attempt}")).await;
            assert!(
                matches!(result, Err(SigningKeyError::UnknownKey)),
                "{attempt}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_seeded_set_missing_the_kid_is_refreshed_once() -> Result<(), Box<dyn Error>> {
        let server = issuer_serving("k1", 1).await;
        let keys = OidcSigningKeys::new(&server.uri(), Duration::from_secs(5));
        keys.seed(serde_json::from_value::<JwkSet>(jwks_json("rotated-away"))?)
            .await;

        keys.decoding_key("k1")
            .await
            .map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    #[tokio::test]
    async fn an_unreachable_issuer_is_unavailable() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let keys = OidcSigningKeys::new(&server.uri(), Duration::from_secs(5));

        let result = keys.decoding_key("k1").await;

        assert!(matches!(result, Err(SigningKeyError::Unavailable(_))));
    }
}
