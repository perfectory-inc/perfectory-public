//! The platform's one verifier of the identity platform's JWTs:
//! local Zitadel JWT verification with the issuer's keys read ahead, shared by foundation-api (staff and
//! service tokens) and the member API (a member's sign-in token).

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use foundation_shared_kernel::panics::in_background;
use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use reqwest::{Client, Url};
use serde::Deserialize;
use tokio::runtime::Handle;
use tokio::sync::{Mutex, RwLock};
use tokio::time::Instant;

const ALLOWED_TOKEN_ALGORITHMS: &[Algorithm] = &[
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::ES256,
    Algorithm::ES384,
];
// The same two values in every area's verifier (tools/semgrep/rules/one-jwks-verifier.yml).
const JWKS_READ_AGAIN_AFTER: Duration = Duration::from_secs(300);
const UNKNOWN_KID_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(30);
/// How long after they were read the keys still stand while the issuer does not answer: far past the few minutes a token
/// lasts, and an end for a key the issuer took back meanwhile.
const JWKS_STAND_AT_MOST: Duration = Duration::from_hours(1);

/// Why a token was not verified.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityTokenVerificationError {
    /// The token is malformed, unsigned by the issuer, expired or for another audience.
    Unauthorized,
    /// The issuer's keys could not be read, or the verifier was configured wrong.
    Infrastructure,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
/// The `principal_kind` claim of a staff or service token.
pub enum VerifiedPrincipalKind {
    /// A staff member signed in to the console.
    Staff,
    /// A service calling as itself.
    Service,
}

impl std::fmt::Display for IdentityTokenVerificationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Unauthorized => "identity token is unauthorized",
            Self::Infrastructure => "identity token verification is unavailable",
        })
    }
}

impl std::error::Error for IdentityTokenVerificationError {}

/// Verifies one issuer's tokens for one audience or more.
///
/// It reads the issuer's keys as it is made, and again behind the requests: one waits for the issuer only when its token
/// names a key that is not held.
#[derive(Clone)]
pub struct IdentityTokenVerifier {
    issuer: String,
    issuer_url: Url,
    audiences: Vec<String>,
    client: Client,
    discovery_url: Url,
    jwks_cache: Arc<RwLock<Option<JwksCache>>>,
    refresh_gate: Arc<Mutex<RefreshState>>,
    unknown_kid_refresh_cooldown: Duration,
}

#[derive(Default)]
struct RefreshState {
    last_unknown_kid_refresh: Option<Instant>,
}

#[derive(Clone)]
struct JwksCache {
    jwks: JwkSet,
    read_at: DateTime<Utc>,
}

impl JwksCache {
    /// Whether the keys still tell who signed.
    fn stands(&self) -> bool {
        self.read_at + JWKS_STAND_AT_MOST > Utc::now()
    }
}

#[derive(Deserialize)]
struct OidcConfiguration {
    jwks_uri: String,
}

/// What an access token says. Zitadel gives every one an id of its own (`jti`), whatever it was asked for with, and an ID
/// token none: signed by the same key for the same audience, that one tells a web who signed in and opens nothing here.
#[derive(Deserialize)]
struct AccessToken<C> {
    #[serde(default)]
    jti: String,
    #[serde(flatten)]
    claims: C,
}

#[derive(Deserialize)]
struct ZitadelClaims {
    sub: String,
    principal_kind: VerifiedPrincipalKind,
}

#[derive(Deserialize)]
struct SubjectClaims {
    sub: String,
}

/// A member's sign-in token: its subject and the platform project's roles granted to them.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct VerifiedMember {
    /// The token's `sub`.
    #[serde(rename = "sub")]
    pub subject: String,
    /// The keys of Zitadel's role claim (`{ role: { org id: domain } }`, asserted into the token by the
    /// project, identity-platform config/member-applications.v1.json); none when the member holds no role.
    #[serde(
        rename = "urn:zitadel:iam:org:project:roles",
        default,
        deserialize_with = "role_keys"
    )]
    pub roles: std::collections::BTreeSet<String>,
    /// A staff member's name as an administrator gave it (identity-platform `infra/zitadel/actions/principal-kind.js`);
    /// a member's token has none.
    #[serde(default)]
    pub staff_name: Option<String>,
}

// The claim's values (the orgs a role is granted in) are not read, only its keys.
#[allow(clippy::zero_sized_map_values)]
fn role_keys<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<std::collections::BTreeSet<String>, D::Error> {
    let roles: std::collections::BTreeMap<String, serde::de::IgnoredAny> =
        Deserialize::deserialize(deserializer)?;
    Ok(roles.into_keys().collect())
}

/// The refusal of a token, its reason logged: the caller is told only that it was refused, and the log holds nothing of
/// the token or its person.
fn refused(reason: &'static str) -> IdentityTokenVerificationError {
    tracing::warn!(reason, "a token was refused");
    IdentityTokenVerificationError::Unauthorized
}

/// The audiences of a comma-separated list, blanks dropped.
fn audiences(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|audience| !audience.is_empty())
        .map(str::to_owned)
        .collect()
}

impl IdentityTokenVerifier {
    /// A verifier of `issuer`'s tokens for `audience`, a comma-separated list of the audiences a token may name
    /// one of (a service that takes both a member's and a staff or service token takes both projects);
    /// each request to the issuer may take `request_timeout`.
    ///
    /// # Errors
    /// [`IdentityTokenVerificationError::Infrastructure`]: the issuer is not an `https` (or loopback)
    /// URL, the audience is blank, or the HTTP client cannot be built.
    pub fn new(
        issuer: impl AsRef<str>,
        audience: impl Into<String>,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, IdentityTokenVerificationError> {
        Self::new_with_unknown_kid_cooldown(
            issuer,
            audience,
            connect_timeout,
            request_timeout,
            UNKNOWN_KID_REFRESH_MIN_INTERVAL,
        )
    }

    /// [`Self::new`] with its own least time between two fetches for an unknown `kid` (tests).
    ///
    /// # Errors
    /// As [`Self::new`].
    pub fn new_with_unknown_kid_cooldown(
        issuer: impl AsRef<str>,
        audience: impl Into<String>,
        connect_timeout: Duration,
        request_timeout: Duration,
        unknown_kid_refresh_cooldown: Duration,
    ) -> Result<Self, IdentityTokenVerificationError> {
        let issuer_url = parse_secure_endpoint_url(issuer.as_ref())?;
        let issuer = issuer_url.as_str().trim_end_matches('/').to_owned();
        let audiences = audiences(&audience.into());
        if audiences.is_empty() {
            return Err(IdentityTokenVerificationError::Infrastructure);
        }
        let discovery_url = issuer_url
            .join("/.well-known/openid-configuration")
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?;
        let client = Client::builder()
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .build()
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?;
        let verifier = Self {
            issuer,
            issuer_url,
            audiences,
            client,
            discovery_url,
            jwks_cache: Arc::new(RwLock::new(None)),
            refresh_gate: Arc::new(Mutex::new(RefreshState::default())),
            unknown_kid_refresh_cooldown,
        };
        // Outside a runtime nothing is served either; the first token then reads the keys.
        if Handle::try_current().is_ok() {
            in_background(verifier.clone().keep_read());
        }
        Ok(verifier)
    }

    async fn keep_read(self) {
        loop {
            tokio::time::sleep(self.read_ahead().await).await;
        }
    }

    /// Reads the keys if it is time to, and says how long until it is again. The ones held stand meanwhile.
    async fn read_ahead(&self) -> Duration {
        let _one_at_a_time = self.refresh_gate.lock().await;
        let read_at = self
            .jwks_cache
            .read()
            .await
            .as_ref()
            .map(|held| held.read_at);
        if let Some(read_at) = read_at {
            let left = read_at + JWKS_READ_AGAIN_AFTER - Utc::now();
            if let Some(left) = left.to_std().ok().filter(|left| !left.is_zero()) {
                return left;
            }
        }
        if let Ok(read) = self.refresh_jwks_cache().await {
            *self.jwks_cache.write().await = Some(read);
            JWKS_READ_AGAIN_AFTER
        } else {
            tracing::warn!("the issuer's keys could not be read; the ones held stand");
            self.unknown_kid_refresh_cooldown
        }
    }

    /// The principal kind of a staff or service token.
    ///
    /// # Errors
    /// [`IdentityTokenVerificationError::Unauthorized`] for any token that does not verify or has no
    /// `principal_kind`; [`IdentityTokenVerificationError::Infrastructure`] when the keys cannot be read.
    pub async fn verify(
        &self,
        bearer: &str,
    ) -> Result<VerifiedPrincipalKind, IdentityTokenVerificationError> {
        let claims: ZitadelClaims = self
            .claims(bearer, &["exp", "iss", "sub", "aud", "principal_kind"])
            .await?;
        if claims.sub.trim().is_empty() {
            return Err(refused("no subject"));
        }
        Ok(claims.principal_kind)
    }

    /// The subject (`sub`) of a member's sign-in token, which carries no `principal_kind`.
    ///
    /// # Errors
    /// As [`Self::verify`], without its `principal_kind` requirement.
    pub async fn verify_subject(
        &self,
        bearer: &str,
    ) -> Result<String, IdentityTokenVerificationError> {
        let claims: SubjectClaims = self.claims(bearer, &["exp", "iss", "sub", "aud"]).await?;
        if claims.sub.trim().is_empty() {
            return Err(refused("no subject"));
        }
        Ok(claims.sub)
    }

    /// [`Self::verify_subject`] with the roles the member's token asserts.
    ///
    /// # Errors
    /// As [`Self::verify_subject`].
    pub async fn verify_member(
        &self,
        bearer: &str,
    ) -> Result<VerifiedMember, IdentityTokenVerificationError> {
        let member: VerifiedMember = self.claims(bearer, &["exp", "iss", "sub", "aud"]).await?;
        if member.subject.trim().is_empty() {
            return Err(refused("no subject"));
        }
        Ok(member)
    }

    async fn claims<C: serde::de::DeserializeOwned>(
        &self,
        bearer: &str,
        required: &[&str],
    ) -> Result<C, IdentityTokenVerificationError> {
        let header = decode_header(bearer).map_err(|_| refused("malformed"))?;
        if !ALLOWED_TOKEN_ALGORITHMS.contains(&header.alg) {
            return Err(refused("algorithm"));
        }
        let kid = header
            .kid
            .as_deref()
            .filter(|kid| !kid.trim().is_empty())
            .ok_or_else(|| refused("no key id"))?;
        let cache = self.cached_jwks_for_kid(kid).await?;
        let jwk = cache.jwks.find(kid).ok_or_else(|| refused("unknown key"))?;
        let decoding_key = DecodingKey::from_jwk(jwk).map_err(|_| refused("unusable key"))?;
        let mut validation = Validation::new(header.alg);
        validation.algorithms = vec![header.alg];
        validation.set_issuer(&[&self.issuer]);
        validation.set_audience(&self.audiences);
        validation.set_required_spec_claims(required);
        validation.validate_aud = true;
        // An `nbf` the token carries is enforced, and one of the wrong JSON type is refused rather
        // than read as absent (jsonwebtoken >= 10.3, GHSA-h395-gr6q-cpjc).
        validation.validate_nbf = true;
        let token = decode::<AccessToken<C>>(bearer, &decoding_key, &validation)
            .map_err(|error| {
                refused(match error.kind() {
                    ErrorKind::ExpiredSignature => "expired",
                    ErrorKind::ImmatureSignature => "not yet valid",
                    ErrorKind::InvalidIssuer => "issuer",
                    ErrorKind::InvalidAudience => "audience",
                    ErrorKind::InvalidSignature => "signature",
                    _ => "claims",
                })
            })?
            .claims;
        if token.jti.trim().is_empty() {
            return Err(refused("no token id"));
        }
        Ok(token.claims)
    }

    async fn cached_jwks_for_kid(
        &self,
        kid: &str,
    ) -> Result<JwksCache, IdentityTokenVerificationError> {
        if let Some(cache) = self.valid_cached_key(kid).await {
            return Ok(cache);
        }

        let mut refresh_state = self.refresh_gate.lock().await;
        if let Some(cache) = self.valid_cached_key(kid).await {
            return Ok(cache);
        }

        let existing_cache = self.jwks_cache.read().await.clone();
        let kid_is_unknown = existing_cache
            .as_ref()
            .is_none_or(|cache| cache.jwks.find(kid).is_none());
        if kid_is_unknown
            && refresh_state
                .last_unknown_kid_refresh
                .is_some_and(|last| last.elapsed() < self.unknown_kid_refresh_cooldown)
        {
            return existing_cache
                .filter(JwksCache::stands)
                .ok_or(IdentityTokenVerificationError::Infrastructure);
        }

        let read = self.refresh_jwks_cache().await;
        let found = read
            .as_ref()
            .map_or(!kid_is_unknown, |read| read.jwks.find(kid).is_some());
        if !found {
            refresh_state.last_unknown_kid_refresh = Some(Instant::now());
        }
        let cache = read?;
        *self.jwks_cache.write().await = Some(cache.clone());
        drop(refresh_state);
        Ok(cache)
    }

    async fn valid_cached_key(&self, kid: &str) -> Option<JwksCache> {
        self.jwks_cache
            .read()
            .await
            .as_ref()
            .filter(|cache| cache.stands() && cache.jwks.find(kid).is_some())
            .cloned()
    }

    async fn refresh_jwks_cache(&self) -> Result<JwksCache, IdentityTokenVerificationError> {
        let configuration = self
            .client
            .get(self.discovery_url.clone())
            .send()
            .await
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?
            .error_for_status()
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?
            .json::<OidcConfiguration>()
            .await
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?;
        let jwks_url = parse_secure_endpoint_url(&configuration.jwks_uri)?;
        if !same_origin(&self.issuer_url, &jwks_url) {
            return Err(IdentityTokenVerificationError::Infrastructure);
        }
        let jwks = self
            .client
            .get(jwks_url)
            .send()
            .await
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?
            .error_for_status()
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?
            .json::<JwkSet>()
            .await
            .map_err(|_| IdentityTokenVerificationError::Infrastructure)?;
        Ok(JwksCache {
            jwks,
            read_at: Utc::now(),
        })
    }
}

/// `raw` as a URL the platform may call: `https`, or `http` to a loopback host, with no credentials.
///
/// # Errors
/// [`IdentityTokenVerificationError::Infrastructure`] for any other.
pub fn parse_secure_endpoint_url(raw: &str) -> Result<Url, IdentityTokenVerificationError> {
    let url = Url::parse(raw).map_err(|_| IdentityTokenVerificationError::Infrastructure)?;
    let host = url
        .host_str()
        .ok_or(IdentityTokenVerificationError::Infrastructure)?;
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err(IdentityTokenVerificationError::Infrastructure);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(IdentityTokenVerificationError::Infrastructure);
    }
    Ok(url)
}

fn same_origin(left: &Url, right: &Url) -> bool {
    left.scheme() == right.scheme()
        && left.host_str() == right.host_str()
        && left.port_or_known_default() == right.port_or_known_default()
}

#[cfg(test)]
mod tests {
    use foundation_disposable_database::issuer;
    use wiremock::{matchers::any, Mock, ResponseTemplate};

    use super::*;

    #[test]
    fn an_audience_list_is_split_and_a_blank_one_is_none() {
        assert_eq!(audiences("111, 222"), ["111", "222"]);
        assert_eq!(audiences("111"), ["111"]);
        assert!(audiences(" , ").is_empty());
    }

    type TestResult = Result<(), Box<dyn std::error::Error + Send + Sync>>;

    const SECOND: Duration = Duration::from_secs(1);

    /// Lets `age` pass since the keys were read.
    async fn aged(verifier: &IdentityTokenVerifier, age: Duration) {
        if let Some(held) = verifier.jwks_cache.write().await.as_mut() {
            held.read_at = Utc::now() - age;
        }
    }

    #[tokio::test]
    async fn a_request_does_not_wait_for_keys_that_are_due() -> TestResult {
        let issuer = issuer::issuer().await;
        let token = issuer::token(&issuer.uri(), "ours", "one", &[])?;
        let verifier = IdentityTokenVerifier::new(issuer.uri(), "ours", SECOND, 5 * SECOND)?;
        // They are read before anyone comes.
        let read = async {
            while verifier.jwks_cache.read().await.is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(5 * SECOND, read).await?;

        // The issuer now takes three seconds, and they are due.
        issuer.reset().await;
        let slow = ResponseTemplate::new(503).set_delay(3 * SECOND);
        Mock::given(any()).respond_with(slow).mount(&issuer).await;
        aged(&verifier, 2 * JWKS_READ_AGAIN_AFTER).await;
        let reading = {
            let verifier = verifier.clone();
            tokio::spawn(async move { verifier.read_ahead().await })
        };
        // The one behind the requests has asked, and holds the gate.
        while issuer
            .received_requests()
            .await
            .is_none_or(|asked| asked.is_empty())
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let answered = tokio::time::timeout(SECOND, verifier.verify_subject(&token));
        assert_eq!(answered.await??, "one");
        // It got none, tries again soon, and the ones held still stand.
        assert_eq!(reading.await?, UNKNOWN_KID_REFRESH_MIN_INTERVAL);
        assert_eq!(verifier.verify_subject(&token).await?, "one");
        Ok(())
    }

    #[tokio::test]
    async fn keys_are_read_again_when_they_are_due() -> TestResult {
        let issuer = issuer::issuer().await;
        let verifier = IdentityTokenVerifier::new(issuer.uri(), "ours", SECOND, SECOND)?;
        verifier.read_ahead().await;
        aged(&verifier, JWKS_READ_AGAIN_AFTER).await;
        // Either this or the one behind the requests, which has just begun, reads them; then no one does.
        for _ in 0..2 {
            let left = verifier.read_ahead().await;
            assert!(left + 60 * SECOND > JWKS_READ_AGAIN_AFTER, "{left:?}");
        }
        let asked = issuer.received_requests().await.map(|asked| asked.len());
        assert_eq!(asked, Some(4));
        Ok(())
    }

    #[tokio::test]
    async fn keys_stand_an_hour_while_the_issuer_does_not_answer() -> TestResult {
        let issuer = issuer::issuer().await;
        let token = issuer::token(&issuer.uri(), "ours", "one", &[])?;
        let verifier = IdentityTokenVerifier::new(issuer.uri(), "ours", SECOND, SECOND)?;
        assert_eq!(verifier.verify_subject(&token).await?, "one");
        issuer.reset().await;
        aged(&verifier, Duration::from_mins(59)).await;
        assert_eq!(verifier.verify_subject(&token).await?, "one");
        aged(&verifier, JWKS_STAND_AT_MOST).await;
        let unread = Err(IdentityTokenVerificationError::Infrastructure);
        assert_eq!(verifier.verify_subject(&token).await, unread);
        // A new process, which has read none, lets no one in.
        let fresh = IdentityTokenVerifier::new(issuer.uri(), "ours", SECOND, SECOND)?;
        assert_eq!(fresh.verify_subject(&token).await, unread);
        Ok(())
    }

    #[test]
    fn a_member_holds_the_keys_of_the_role_claim_and_none_without_it() -> serde_json::Result<()> {
        let with: VerifiedMember = serde_json::from_value(serde_json::json!({
            "sub": "member",
            "urn:zitadel:iam:org:project:roles": { "Operator": { "1": "d" }, "Broker": { "1": "d" } },
        }))?;
        assert_eq!(with.subject, "member");
        assert_eq!(
            with.roles.into_iter().collect::<Vec<_>>(),
            ["Broker", "Operator"]
        );
        let without: VerifiedMember =
            serde_json::from_value(serde_json::json!({ "sub": "member" }))?;
        assert!(without.roles.is_empty());
        Ok(())
    }
}
