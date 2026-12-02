//! Zitadel 서명 키 — 공짱의 `JWKS` 캐시 하나(`jsonwebtoken` `JwkSet` + `DecodingKey::from_jwk`).
//!
//! 발급자의 발견 문서(`/.well-known/openid-configuration`)가 이름한 `jwks_uri` 에서 키 묶음을 읽어
//! [`JWKS_CACHE_MAX_AGE`] 동안 쓴다. 묶음에 없는 `kid` 는 마지막으로 받은 뒤
//! [`UNKNOWN_KID_REFRESH_MIN_INTERVAL`] 이 지나야 다시 받고, 동시에 온 요청은 받기 하나를 기다린다 —
//! 아무 `kid` 나 붙인 토큰이 요청마다 IdP 를 부르던 결함(2026-12-02 감사)을 막는다. 두 값은 루트 계약
//! `tools/token-verification.contract.json` 의 값이고 `scripts/guard/one-jwks-verifier.py` 가 맞춰 본다.

use std::sync::Arc;
use std::time::Duration;

use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::DecodingKey;
use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};
use tokio::time::Instant;

use crate::errors::AuthError;

/// 받은 키 묶음을 쓰는 시간.
pub const JWKS_CACHE_MAX_AGE: Duration = Duration::from_secs(300);
/// 모르는 `kid` 때문에 다시 받는 사이의 최소 간격.
pub const UNKNOWN_KID_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(30);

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

/// 발급자 하나의 서명 키.
pub struct JwksCache {
    discovery_url: String,
    http: reqwest::Client,
    cache: RwLock<Option<CachedKeys>>,
    refresh_gate: Mutex<RefreshState>,
}

impl JwksCache {
    /// `issuer` 의 키. 첫 받기는 [`Self::decoding_key`] 를 처음 부를 때 한다.
    #[must_use]
    pub fn new(issuer: &str, http: reqwest::Client) -> Self {
        Self {
            discovery_url: format!(
                "{}/.well-known/openid-configuration",
                issuer.trim_end_matches('/')
            ),
            http,
            cache: RwLock::new(None),
            refresh_gate: Mutex::new(RefreshState::default()),
        }
    }

    /// `kid` 로 서명한 토큰을 확인할 키.
    ///
    /// # Errors
    ///
    /// 받기·해석 실패 → [`AuthError::JwksFetchFailed`]. 발급자의 묶음에 `kid` 가 없으면
    /// [`AuthError::UnknownKey`](최소 간격 안에 이미 한 번 받았는데도 없을 때 포함).
    pub async fn decoding_key(&self, kid: &str) -> Result<DecodingKey, AuthError> {
        let jwks = self.jwks_for_kid(kid).await?;
        let jwk = jwks.find(kid).ok_or(AuthError::UnknownKey)?;
        DecodingKey::from_jwk(jwk).map_err(|error| AuthError::JwksFetchFailed(error.to_string()))
    }

    /// Holds `jwks` as if it had just been fetched, for the verifier's tests.
    #[cfg(test)]
    pub(crate) async fn seed(&self, jwks: JwkSet) {
        *self.cache.write().await = Some(CachedKeys {
            jwks: Arc::new(jwks),
            fetched_at: Instant::now(),
        });
    }

    async fn fresh_with_kid(&self, kid: &str) -> Option<Arc<JwkSet>> {
        self.cache
            .read()
            .await
            .as_ref()
            .filter(|cached| cached.is_fresh() && cached.jwks.find(kid).is_some())
            .map(|cached| Arc::clone(&cached.jwks))
    }

    async fn jwks_for_kid(&self, kid: &str) -> Result<Arc<JwkSet>, AuthError> {
        if let Some(jwks) = self.fresh_with_kid(kid).await {
            return Ok(jwks);
        }
        // 받기는 한 번에 하나: 여기서 기다린 요청은 앞선 받기가 넣은 묶음을 찾는다.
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
                Some(cached) if cached.is_fresh() => Err(AuthError::UnknownKey),
                _ => Err(AuthError::JwksFetchFailed(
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

    async fn fetch(&self) -> Result<JwkSet, AuthError> {
        let failed = |error: reqwest::Error| AuthError::JwksFetchFailed(error.to_string());
        let configuration = self
            .http
            .get(&self.discovery_url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(failed)?
            .json::<OpenIdConfiguration>()
            .await
            .map_err(failed)?;
        self.http
            .get(configuration.jwks_uri)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(failed)?
            .json::<JwkSet>()
            .await
            .map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn values_match_the_root_contract() {
        assert_eq!(JWKS_CACHE_MAX_AGE.as_secs(), 300);
        assert_eq!(UNKNOWN_KID_REFRESH_MIN_INTERVAL.as_secs(), 30);
    }

    async fn expect_err(cache: &JwksCache, kid: &str) -> AuthError {
        match cache.decoding_key(kid).await {
            Ok(_) => panic!("expected error, got Ok"),
            Err(e) => e,
        }
    }

    #[tokio::test]
    async fn fetch_failure_when_issuer_unreachable() {
        let cache = JwksCache::new(
            "http://127.0.0.1:1", // 의도적으로 닫힌 포트
            reqwest::Client::new(),
        );
        let err = expect_err(&cache, "any-kid").await;
        assert!(matches!(err, AuthError::JwksFetchFailed(_)));
    }

    #[tokio::test]
    async fn fetch_failure_with_invalid_url_scheme() {
        let cache = JwksCache::new("not-a-url", reqwest::Client::new());
        let err = expect_err(&cache, "any-kid").await;
        assert!(matches!(err, AuthError::JwksFetchFailed(_)));
    }

    /// The 2026-12-02 amplification: an unknown `kid` refetched on every request. After one
    /// failed attempt, unknown kids inside the minimum interval do not reach the issuer again.
    #[tokio::test]
    async fn unknown_kids_inside_the_minimum_interval_do_not_refetch() {
        let cache = JwksCache::new("http://127.0.0.1:1", reqwest::Client::new());
        assert!(matches!(
            expect_err(&cache, "forged-1").await,
            AuthError::JwksFetchFailed(ref reason) if !reason.contains("moments ago")
        ));
        // The second unknown kid is answered from the gate, without a second fetch.
        assert!(matches!(
            expect_err(&cache, "forged-2").await,
            AuthError::JwksFetchFailed(ref reason) if reason.contains("moments ago")
        ));
    }

    #[tokio::test]
    async fn a_fresh_set_without_the_kid_answers_unknown_key_after_one_refresh() {
        let cache = JwksCache::new("http://127.0.0.1:1", reqwest::Client::new());
        cache
            .seed(serde_json::from_value(serde_json::json!({"keys": []})).unwrap())
            .await;
        // First unknown kid tries one refresh (the issuer is closed: fetch failure).
        assert!(matches!(
            expect_err(&cache, "forged-1").await,
            AuthError::JwksFetchFailed(_)
        ));
        // Inside the interval the fresh set answers: unknown key, no fetch.
        assert!(matches!(
            expect_err(&cache, "forged-2").await,
            AuthError::UnknownKey
        ));
    }
}
