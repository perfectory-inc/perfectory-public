//! Signing a staff member in with Zitadel: authorization code + PKCE + nonce, confidential client,
//! and the ID token verified before anyone is signed in.
//!
//! The protocol is `openidconnect` 4.1, not ours: discovery, the authorization URL, the code and
//! refresh exchanges, and the ID token's signature, issuer, audience, expiry and nonce. What is
//! decided here, against that crate's defaults (`src/verification/mod.rs`, `src/client.rs` of
//! 4.1.0):
//! - Only RS256 signatures count. The crate would take the algorithms the discovery document lists,
//!   and with the client secret also HS256; Zitadel signs ID tokens with its RS256 keys.
//! - Zitadel puts the project id beside the client id in `aud`; the crate refuses any other
//!   audience unless told, so the project id, and nothing else, is trusted.
//! - The signing keys are read at every sign-in, so a key Zitadel rotated in is used at once.
//! - The access token's hash (`at_hash`) is checked when the ID token carries one.
//! - Every relayed request asks the issuer what its token still stands for (RFC 7662): an account
//!   turned off or a role taken away holds from the next request, not from the token's end.
//! - Userinfo must name the same `sub` as the verified ID token (OIDC Core 1.0 §5.3.2).

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use openidconnect::core::{
    CoreAuthDisplay, CoreAuthPrompt, CoreAuthenticationFlow, CoreClaimName, CoreClaimType,
    CoreClient, CoreClientAuthMethod, CoreGrantType, CoreIdTokenVerifier, CoreJsonWebKey,
    CoreJsonWebKeySet, CoreJweContentEncryptionAlgorithm, CoreJweKeyManagementAlgorithm,
    CoreJwsSigningAlgorithm, CoreResponseMode, CoreResponseType, CoreSubjectIdentifierType,
    CoreTokenResponse, CoreUserInfoClaims,
};
use openidconnect::{
    AccessTokenHash, AdditionalProviderMetadata, AuthorizationCode, ClientId, ClientSecret,
    CsrfToken, EndpointMaybeSet, EndpointNotSet, EndpointSet, IssuerUrl, Nonce,
    OAuth2TokenResponse, PkceCodeChallenge, PkceCodeVerifier, ProviderMetadata, RedirectUrl,
    RefreshToken, RequestTokenError, Scope, TokenResponse,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::config::Config;
use crate::session::SESSION_TTL;

/// The discovery fields the crate's core metadata leaves out.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EndSessionMetadata {
    /// RP-initiated logout endpoint.
    pub end_session_endpoint: Option<Url>,
    /// Token introspection endpoint.
    pub introspection_endpoint: Option<Url>,
}
impl AdditionalProviderMetadata for EndSessionMetadata {}

type Metadata = ProviderMetadata<
    EndSessionMetadata,
    CoreAuthDisplay,
    CoreClientAuthMethod,
    CoreClaimName,
    CoreClaimType,
    CoreGrantType,
    CoreJweContentEncryptionAlgorithm,
    CoreJweKeyManagementAlgorithm,
    CoreJsonWebKey,
    CoreResponseMode,
    CoreResponseType,
    CoreSubjectIdentifierType,
>;

type Client = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

/// The issuer as discovered, and the client registered with it.
pub struct Provider {
    metadata: Metadata,
    client: Client,
    client_id: ClientId,
    client_secret: String,
    /// Where a token is asked about, and the issuer's host when that is Zitadel's private name.
    introspection: (Url, Option<String>),
    project_id: String,
    org_id: String,
    /// Where the browser goes to sign out, on the console's origin.
    pub end_session_endpoint: Option<Url>,
}

/// A sign-in leaving for the issuer: where to send the browser and what to keep until it is back.
pub struct Authorization {
    /// The authorization URL, on the console's origin.
    pub url: Url,
    /// The `state` the callback must bring back.
    pub state: String,
    /// The PKCE verifier.
    pub verifier: String,
    /// The nonce the ID token must carry.
    pub nonce: String,
}

/// Tokens the server keeps; the browser never sees them.
#[derive(Clone, Debug)]
pub struct Tokens {
    /// JWT access token Foundation verifies.
    pub access_token: String,
    /// Refresh token (`offline_access`).
    pub refresh_token: Option<String>,
    /// How long the access token lives.
    pub expires_in: Option<Duration>,
    /// The verified ID token, kept only to hint the sign-out.
    pub id_token: Option<String>,
}

impl Tokens {
    fn from_response(response: &CoreTokenResponse) -> Self {
        Self {
            access_token: response.access_token().secret().clone(),
            refresh_token: response.refresh_token().map(|token| token.secret().clone()),
            expires_in: response.expires_in(),
            id_token: response.id_token().map(ToString::to_string),
        }
    }
}

/// Who signed in: the verified ID token's subject, with the name and mail userinfo gives for it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Identity {
    /// Zitadel user id; identity-platform's staff row is keyed by it.
    pub sub: String,
    /// Display name.
    #[serde(default)]
    pub name: String,
    /// Mail.
    #[serde(default)]
    pub email: String,
}

/// Why signing in failed.
#[derive(Debug, thiserror::Error)]
pub enum OidcError {
    /// The issuer could not be read, or its discovery document is not this issuer's.
    #[error("discovery failed: {0}")]
    Discovery(String),
    /// The configured URLs cannot be used.
    #[error("configuration: {0}")]
    Configuration(String),
    /// The issuer refused the refresh token: it ended, or the account may not sign in.
    #[error("the refresh token was refused: {0}")]
    RefreshRefused(String),
    /// The issuer refused the code or verifier, or could not be reached.
    #[error("token request failed: {0}")]
    Token(String),
    /// The token response carries no ID token.
    #[error("the token response carries no ID token")]
    NoIdToken,
    /// The ID token's signature, issuer, audience, expiry or nonce does not hold.
    #[error("the ID token does not verify: {0}")]
    IdToken(String),
    /// The access token is not the one the ID token was issued with.
    #[error("the access token does not match the ID token's at_hash")]
    AccessTokenMismatch,
    /// The issuer could not say what a token stands for.
    #[error("introspection failed: {0}")]
    Introspection(String),
    /// The person gave their credentials before the longest a session may be left unused.
    #[error("the credentials were given too long ago")]
    Stale,
    /// Userinfo failed or names another subject.
    #[error("userinfo failed: {0}")]
    UserInfo(String),
}

/// The project roles an access token or its introspection names, each with the organizations that
/// gave it.
#[derive(Default, Deserialize)]
struct RoleClaims {
    #[serde(rename = "urn:zitadel:iam:org:project:roles", default)]
    roles: std::collections::BTreeMap<String, serde_json::Value>,
}

impl RoleClaims {
    fn roles(self) -> BTreeSet<String> {
        self.roles.into_keys().collect()
    }
}

/// An introspection's answer (RFC 7662 §2.2).
#[derive(Deserialize)]
struct Standing {
    active: bool,
    #[serde(flatten)]
    claims: RoleClaims,
}

/// The project roles `access_token` was issued with: what the services it is relayed to go by. Read
/// without its signature, which they verify; a token that is no JWT names none.
#[must_use]
pub fn issued_roles(access_token: &str) -> BTreeSet<String> {
    access_token
        .split('.')
        .nth(1)
        .and_then(|claims| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(claims)
                .ok()
        })
        .and_then(|claims| serde_json::from_slice::<RoleClaims>(&claims).ok())
        .unwrap_or_default()
        .roles()
}

/// Where a token is asked about: the issuer's own `endpoint`, or its path at Zitadel's private name
/// with the issuer's host beside it.
fn introspection(
    endpoint: Option<Url>,
    config: &Config,
) -> Result<(Url, Option<String>), OidcError> {
    let endpoint = endpoint
        .ok_or_else(|| OidcError::Discovery("it names no introspection endpoint".to_owned()))?;
    let Some(mut internal) = config.issuer_internal.clone() else {
        return Ok((endpoint, None));
    };
    internal.set_path(endpoint.path());
    Ok((internal, config.issuer.host_str().map(ToOwned::to_owned)))
}

/// The scopes Dawneer asks for besides `openid`. The project audience scope is what makes
/// Foundation accept the access token (`aud` must hold the project id); the organization scope
/// makes the login look a user name or mail address up in the staff organization alone, so a
/// member account with the same address neither collides nor signs in here.
fn scopes(project_id: &str, org_id: &str) -> [String; 5] {
    [
        "profile".to_owned(),
        "email".to_owned(),
        "offline_access".to_owned(),
        format!("urn:zitadel:iam:org:project:id:{project_id}:aud"),
        format!("urn:zitadel:iam:org:id:{org_id}"),
    ]
}

impl Provider {
    /// Reads the issuer's discovery document and registers the client with it.
    ///
    /// The browser opens the issuer's own authorization and end-session endpoints, as its discovery
    /// document names them (the issuer is public on AWS); the
    /// server's own calls (token, keys, userinfo) go to the issuer too.
    ///
    /// # Errors
    /// Returns [`OidcError`] when the document cannot be read, names another issuer, or the
    /// console's redirect URI cannot be formed.
    pub async fn discover(http: &reqwest::Client, config: &Config) -> Result<Self, OidcError> {
        let issuer = IssuerUrl::new(config.issuer.as_str().trim_end_matches('/').to_owned())
            .map_err(|error| OidcError::Configuration(error.to_string()))?;
        let metadata = Metadata::discover_async(issuer, http)
            .await
            .map_err(|error| OidcError::Discovery(error.to_string()))?;
        let end_session_endpoint = metadata.additional_metadata().end_session_endpoint.clone();
        let introspection = introspection(
            metadata
                .additional_metadata()
                .introspection_endpoint
                .clone(),
            config,
        )?;
        let redirect = config
            .redirect_uri()
            .map_err(|error| OidcError::Configuration(error.to_string()))?;
        let client_id = ClientId::new(config.client_id.clone());
        let client = CoreClient::from_provider_metadata(
            metadata.clone(),
            client_id.clone(),
            Some(ClientSecret::new(config.client_secret.clone())),
        )
        .set_redirect_uri(RedirectUrl::from_url(redirect));
        Ok(Self {
            metadata,
            client,
            client_id,
            client_secret: config.client_secret.clone(),
            introspection,
            project_id: config.project_id.clone(),
            org_id: config.org_id.clone(),
            end_session_endpoint,
        })
    }

    /// A new sign-in: the authorization URL with a fresh `state`, PKCE challenge and nonce. `ask` has the issuer take
    /// the person's credentials again whatever session it holds.
    #[must_use]
    pub fn authorize(&self, ask: bool) -> Authorization {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let request = self
            .client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scopes(
                scopes(&self.project_id, &self.org_id)
                    .into_iter()
                    .map(Scope::new),
            )
            .set_max_age(SESSION_TTL)
            .set_pkce_challenge(challenge);
        let (url, state, nonce) = if ask {
            request.add_prompt(CoreAuthPrompt::Login)
        } else {
            request
        }
        .url();
        Authorization {
            url,
            state: state.secret().clone(),
            verifier: verifier.secret().clone(),
            nonce: nonce.secret().clone(),
        }
    }

    fn id_token_verifier(&self, keys: CoreJsonWebKeySet) -> CoreIdTokenVerifier<'_> {
        let project_id = self.project_id.clone();
        // A public-client verifier holds no client secret, so an HMAC-signed token cannot verify
        // even if the allowed algorithms ever widened.
        CoreIdTokenVerifier::new_public_client(
            self.client_id.clone(),
            self.metadata.issuer().clone(),
            keys,
        )
        .set_allowed_algs([CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256])
        .set_other_audience_verifier_fn(move |audience| **audience == project_id)
    }

    /// Trades the authorization code for tokens and signs the staff member in only when the ID
    /// token verifies against the nonce this sign-in sent.
    ///
    /// # Errors
    /// Returns [`OidcError`] when the issuer refuses, the ID token is missing or does not verify,
    /// the access token is not the ID token's, or userinfo names another subject. [`OidcError::Stale`] when the person
    /// gave their credentials longer ago than [`SESSION_TTL`]: Zitadel 4.21.0's login page does not read `max_age`.
    pub async fn finish(
        &self,
        http: &reqwest::Client,
        code: String,
        verifier: String,
        nonce: String,
    ) -> Result<(Identity, Tokens), OidcError> {
        let response = self
            .client
            .exchange_code(AuthorizationCode::new(code))
            .map_err(|error| OidcError::Configuration(error.to_string()))?
            .set_pkce_verifier(PkceCodeVerifier::new(verifier))
            .request_async(http)
            .await
            .map_err(|error| OidcError::Token(error.to_string()))?;
        let id_token = response.id_token().ok_or(OidcError::NoIdToken)?;
        let keys = CoreJsonWebKeySet::fetch_async(self.metadata.jwks_uri(), http)
            .await
            .map_err(|error| OidcError::Discovery(error.to_string()))?;
        let id_token_verifier = self.id_token_verifier(keys);
        let claims = id_token
            .claims(&id_token_verifier, &Nonce::new(nonce))
            .map_err(|error| OidcError::IdToken(error.to_string()))?;
        if let Some(expected) = claims.access_token_hash() {
            let actual = AccessTokenHash::from_token(
                response.access_token(),
                id_token
                    .signing_alg()
                    .map_err(|error| OidcError::IdToken(error.to_string()))?,
                id_token
                    .signing_key(&id_token_verifier)
                    .map_err(|error| OidcError::IdToken(error.to_string()))?,
            )
            .map_err(|error| OidcError::IdToken(error.to_string()))?;
            if actual != *expected {
                return Err(OidcError::AccessTokenMismatch);
            }
        }
        let given = claims.auth_time().map(SystemTime::from);
        if given.is_none_or(|given| given + SESSION_TTL < SystemTime::now()) {
            return Err(OidcError::Stale);
        }
        let subject = claims.subject().clone();
        let info: CoreUserInfoClaims = self
            .client
            .user_info(response.access_token().clone(), Some(subject.clone()))
            .map_err(|error| OidcError::Configuration(error.to_string()))?
            .request_async(http)
            .await
            .map_err(|error| OidcError::UserInfo(error.to_string()))?;
        let identity = Identity {
            sub: subject.as_str().to_owned(),
            name: info
                .name()
                .and_then(|name| name.get(None))
                .map(|name| name.as_str().to_owned())
                .unwrap_or_default(),
            email: info
                .email()
                .map(|email| email.as_str().to_owned())
                .unwrap_or_default(),
        };
        Ok((identity, Tokens::from_response(&response)))
    }

    /// Trades a refresh token for a new access token.
    ///
    /// # Errors
    /// [`OidcError::RefreshRefused`] when the issuer refuses the refresh token; any other
    /// [`OidcError`] when it could not answer, and the same token may work later.
    pub async fn refresh(
        &self,
        http: &reqwest::Client,
        refresh_token: &str,
    ) -> Result<Tokens, OidcError> {
        let refresh_token = RefreshToken::new(refresh_token.to_owned());
        let response = self
            .client
            .exchange_refresh_token(&refresh_token)
            .map_err(|error| OidcError::Configuration(error.to_string()))?
            .request_async(http)
            .await
            .map_err(|error| match &error {
                // Zitadel says `invalid_request`, not `invalid_grant`, for a locked account, so
                // only what the issuer says of itself is not a refusal (RFC 6749 §4.1.2.1).
                RequestTokenError::ServerResponse(said)
                    if !["server_error", "temporarily_unavailable"]
                        .contains(&said.error().as_ref()) =>
                {
                    OidcError::RefreshRefused(error.to_string())
                }
                _ => OidcError::Token(error.to_string()),
            })?;
        Ok(Tokens::from_response(&response))
    }

    /// The project roles `access_token`'s account holds now, or `None` when the token no longer
    /// stands: the account was turned off, or a renewal replaced it.
    ///
    /// # Errors
    /// Returns [`OidcError::Introspection`] when the issuer could not answer.
    pub async fn standing(
        &self,
        http: &reqwest::Client,
        access_token: &str,
    ) -> Result<Option<BTreeSet<String>>, OidcError> {
        let failed = |error: reqwest::Error| OidcError::Introspection(error.to_string());
        let (url, issuer_host) = &self.introspection;
        let mut request = http
            .post(url.clone())
            .timeout(Duration::from_secs(5))
            .basic_auth(self.client_id.as_str(), Some(&self.client_secret))
            .form(&[("token", access_token)]);
        if let Some(host) = issuer_host {
            // Zitadel answers by the host its issuer has, and TLS ends before it.
            request = request
                .header(reqwest::header::HOST, host)
                .header("X-Forwarded-Proto", "https");
        }
        let said: Standing = request
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(failed)?
            .json()
            .await
            .map_err(failed)?;
        Ok(said.active.then(|| said.claims.roles()))
    }

    /// The client id, for the sign-out request.
    #[must_use]
    pub fn client_id(&self) -> &str {
        self.client_id.as_str()
    }
}

/// A fresh random value, base64url, for session ids and CSRF tokens.
///
/// # Errors
/// Returns an error if the operating system has no randomness to give.
pub fn random_token(bytes: usize) -> Result<String, getrandom::Error> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;
    let mut buffer = vec![0_u8; bytes];
    getrandom::fill(&mut buffer)?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}
